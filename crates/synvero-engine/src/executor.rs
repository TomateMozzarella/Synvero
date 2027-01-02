use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::{ErrorKind, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use synvero_core::{
    build_plan, evaluate_safety_per_side, ActionKind, BaselineEntry, CompareMethod, ConflictKind,
    ConflictRecord, DeletionPolicy, ExecutionResult, FileEntry, FilterError, JobConfig, PathFilter,
    PlanItem, ProbeStatus, RunErrorItem, RunRecord, RunStatus, SafetyCheck, SyncPlan,
    SyncProgressEvent, TransferConfig,
};
use synvero_state::{ConfigError, DbError, PathsError, StateDb};
use synvero_storage::{Endpoint, StorageError};
use thiserror::Error;
use uuid::Uuid;

use crate::throttle::{BandwidthLimiter, ThrottledReader};

pub type ProgressCallback = Arc<dyn Fn(SyncProgressEvent) + Send + Sync>;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("paths error: {0}")]
    Paths(#[from] PathsError),
    #[error("config error: {0}")]
    Config(#[from] ConfigError),
    #[error("database error: {0}")]
    Database(#[from] DbError),
    #[error("storage error: {0}")]
    Storage(#[from] StorageError),
    #[error("filter error: {0}")]
    Filter(#[from] FilterError),
    #[error("job not found: {0}")]
    JobNotFound(String),
    #[error("conflict not found: {0}")]
    ConflictNotFound(String),
    #[error("endpoint unavailable ({side}): {reason}")]
    EndpointUnavailable { side: &'static str, reason: String },
    #[error("endpoint identity mismatch ({side}): expected '{expected}', found {actual:?}")]
    IdentityMismatch {
        side: &'static str,
        expected: String,
        actual: Option<String>,
    },
    #[error("invalid endpoint configuration: {0}")]
    InvalidEndpointConfiguration(String),
    #[error("sync plan changed since preview: {0}")]
    PlanChanged(String),
    #[error("sync blocked by deletion safety guard: {}", .0.reasons.join(" "))]
    BlockedBySafety(SafetyCheck),
    #[error("insufficient free disk space on target: {available_mb} MB available, {required_mb} MB required")]
    InsufficientDiskSpace { available_mb: u64, required_mb: u64 },
    #[error("sync hook failed: {0}")]
    HookFailed(String),
    #[error("{0}")]
    BackupCrypto(String),
}

fn ensure_ready(side: &'static str, status: ProbeStatus) -> Result<(), EngineError> {
    match status {
        ProbeStatus::Ready { .. } => Ok(()),
        ProbeStatus::TargetUnavailable { reason } => {
            Err(EngineError::EndpointUnavailable { side, reason })
        }
        ProbeStatus::TargetIdentityMismatch { expected, actual } => {
            Err(EngineError::IdentityMismatch {
                side,
                expected,
                actual,
            })
        }
    }
}

pub(crate) fn compute_endpoint_blake3(ep: &dyn Endpoint, relative_path: &str) -> Option<String> {
    let (mut reader, _) = ep.open_read(relative_path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hasher.finalize().to_hex().to_string())
}

/// P0-01: Lazily compute BLAKE3 hashes for candidate `(copy, delete)` rename pairs that share
/// the same byte size so the planner only emits `RenameOnTarget` for provably identical content.
fn populate_rename_candidate_hashes(
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    source_entries: &mut BTreeMap<String, FileEntry>,
    target_entries: &mut BTreeMap<String, FileEntry>,
) {
    let copy_sizes: HashSet<u64> = source_entries
        .iter()
        .filter(|(p, _)| !target_entries.contains_key(*p))
        .map(|(_, e)| e.size)
        .collect();
    if copy_sizes.is_empty() {
        return;
    }

    let candidate_sizes: HashSet<u64> = target_entries
        .iter()
        .filter(|(p, e)| !source_entries.contains_key(*p) && copy_sizes.contains(&e.size))
        .map(|(_, e)| e.size)
        .collect();
    if candidate_sizes.is_empty() {
        return;
    }

    for (path, entry) in source_entries.iter_mut() {
        if !target_entries.contains_key(path)
            && candidate_sizes.contains(&entry.size)
            && entry.hash.is_none()
        {
            entry.hash = compute_endpoint_blake3(source_ep, path);
        }
    }
    for (path, entry) in target_entries.iter_mut() {
        if !source_entries.contains_key(path)
            && candidate_sizes.contains(&entry.size)
            && entry.hash.is_none()
        {
            entry.hash = compute_endpoint_blake3(target_ep, path);
        }
    }
}

struct PlanContext {
    plan: SyncPlan,
    source_entries: BTreeMap<String, FileEntry>,
    target_entries: BTreeMap<String, FileEntry>,
    baseline: BTreeMap<String, BaselineEntry>,
    filter: PathFilter,
}

pub fn plan_with_endpoints(
    job: &JobConfig,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
) -> Result<SyncPlan, EngineError> {
    Ok(plan_with_endpoints_internal(job, source_ep, target_ep, db)?.plan)
}

fn plan_with_endpoints_internal(
    job: &JobConfig,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
) -> Result<PlanContext, EngineError> {
    let source_probe = source_ep.probe(
        job.source.expected_marker_id.as_deref(),
        job.source.require_marker,
    );
    ensure_ready("source", source_probe)?;

    let target_probe = target_ep.probe(
        job.target.expected_marker_id.as_deref(),
        job.target.require_marker,
    );
    ensure_ready("target", target_probe)?;

    // P0-05: Validate single-file vs directory endpoint combinations before scanning.
    let source_single = source_ep.is_single_file();
    let target_single = target_ep.is_single_file();
    if source_single.is_none() && target_single.is_some() {
        return Err(EngineError::InvalidEndpointConfiguration(
            "Cannot synchronize a directory source into a single-file target.".into(),
        ));
    }
    if let (Some(src_name), Some(dst_name)) = (&source_single, &target_single) {
        if src_name != dst_name {
            return Err(EngineError::InvalidEndpointConfiguration(format!(
                "Single-file sync requires matching file names or a target directory (source '{src_name}' vs target '{dst_name}')."
            )));
        }
    }

    let versions_dir = match &job.deletion_policy {
        DeletionPolicy::Versioning { folder_name, .. }
        | DeletionPolicy::StaggeredVersioning { folder_name, .. } => Some(folder_name.clone()),
        _ => None,
    };

    // P0-05: Only load `.synveroignore` when the source is a directory (never read a single-file source as ignore rules).
    let mut ignore_lines = Vec::new();
    if source_single.is_none() {
        if let Ok((mut reader, _)) = source_ep.open_read(".synveroignore") {
            let mut raw = String::new();
            if std::io::Read::read_to_string(&mut reader, &mut raw).is_ok() {
                ignore_lines.extend(raw.lines().map(str::to_string));
            }
        }
    }

    let filter = PathFilter::from_config_with_ignore_lines(&job.filters, &ignore_lines)?
        .with_ignored_root_dir(versions_dir);
    let compute_hash = job.compare_method == CompareMethod::ContentHash;

    let mut source_entries = source_ep.scan(&filter, compute_hash)?;
    let mut target_entries = target_ep.scan(&filter, compute_hash)?;

    // P0-05: When syncing a single file into a directory target, scope the target view strictly
    // to that file so Mirror/TwoWay never sees or deletes unrelated files in the target folder.
    if let (Some(src_name), None) = (&source_single, &target_single) {
        target_entries.retain(|k, _| k == src_name);
    }

    // P0-01: Verify rename candidates by BLAKE3 hash even in SizeAndTime mode.
    if job.detect_renames && !compute_hash {
        populate_rename_candidate_hashes(
            source_ep,
            target_ep,
            &mut source_entries,
            &mut target_entries,
        );
    }

    // N11, V07, W17 & W20: Only trust an existing baseline when resolved source/target roots,
    // sync mode, AND comparison method are positively confirmed in `job_endpoint_state`.
    // Legacy pre-0.9.21 rows without a binding (or rows from a different mode/compare method)
    // are isolated so unverified baselines never trigger deletions or silent overwrites.
    let resolved_src = synvero_storage::resolve_endpoint_identity(&job.source.path);
    let resolved_dst = synvero_storage::resolve_endpoint_identity(&job.target.path);
    let cur_mode = sync_mode_str(job.mode);
    let cur_cmp = compare_method_str(job.compare_method);
    let baseline_trusted = db.get_job_binding_state(&job.id)?.is_some_and(|st| {
        st.resolved_source_root == resolved_src
            && st.resolved_target_root == resolved_dst
            && st.last_mode == cur_mode
            && st.last_compare_method == cur_cmp
    });
    let baseline = if baseline_trusted {
        db.load_baseline(&job.id)?
    } else {
        BTreeMap::new()
    };
    let plan = build_plan(job, &source_entries, &target_entries, &baseline);
    Ok(PlanContext {
        plan,
        source_entries,
        target_entries,
        baseline,
        filter,
    })
}

fn sync_mode_str(mode: synvero_core::SyncMode) -> &'static str {
    match mode {
        synvero_core::SyncMode::Update => "update",
        synvero_core::SyncMode::Mirror => "mirror",
        synvero_core::SyncMode::TwoWay => "two_way",
        synvero_core::SyncMode::AddOnly => "add_only",
        synvero_core::SyncMode::Restore => "restore",
        synvero_core::SyncMode::Custom => "custom",
    }
}

fn compare_method_str(method: CompareMethod) -> &'static str {
    match method {
        CompareMethod::SizeAndTime => "size_and_time",
        CompareMethod::ContentHash => "content_hash",
    }
}

#[derive(Default)]
struct ExecutionCounters {
    files_copied: u32,
    files_updated: u32,
    files_deleted: u32,
    bytes_transferred: u64,
    errors: Vec<RunErrorItem>,
}

pub fn execute_with_endpoints(
    job: &JobConfig,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
    allow_guarded_deletions: bool,
) -> Result<ExecutionResult, EngineError> {
    execute_with_endpoints_verified(
        job,
        source_ep,
        target_ep,
        db,
        allow_guarded_deletions,
        &[],
        None,
        None,
        None,
    )
}

pub fn execute_with_endpoints_progress(
    job: &JobConfig,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
    allow_guarded_deletions: bool,
    cancel_flag: Option<Arc<AtomicBool>>,
    on_progress: Option<ProgressCallback>,
) -> Result<ExecutionResult, EngineError> {
    execute_with_endpoints_verified(
        job,
        source_ep,
        target_ep,
        db,
        allow_guarded_deletions,
        &[],
        None,
        cancel_flag,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn execute_with_endpoints_filtered(
    job: &JobConfig,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
    allow_guarded_deletions: bool,
    skip_paths: &[String],
    cancel_flag: Option<Arc<AtomicBool>>,
    on_progress: Option<ProgressCallback>,
) -> Result<ExecutionResult, EngineError> {
    execute_with_endpoints_verified(
        job,
        source_ep,
        target_ep,
        db,
        allow_guarded_deletions,
        skip_paths,
        None,
        cancel_flag,
        on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn execute_with_endpoints_verified(
    job: &JobConfig,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
    allow_guarded_deletions: bool,
    skip_paths: &[String],
    expected_plan_fingerprint: Option<&str>,
    cancel_flag: Option<Arc<AtomicBool>>,
    on_progress: Option<ProgressCallback>,
) -> Result<ExecutionResult, EngineError> {
    execute_with_endpoints_inner(
        job,
        source_ep,
        target_ep,
        db,
        allow_guarded_deletions,
        skip_paths,
        expected_plan_fingerprint,
        cancel_flag,
        on_progress,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn execute_with_endpoints_sub_run(
    job: &JobConfig,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
    allow_guarded_deletions: bool,
    skip_paths: &[String],
    expected_plan_fingerprint: Option<&str>,
    cancel_flag: Option<Arc<AtomicBool>>,
    on_progress: Option<ProgressCallback>,
    parent_run_id: &str,
) -> Result<ExecutionResult, EngineError> {
    execute_with_endpoints_inner(
        job,
        source_ep,
        target_ep,
        db,
        allow_guarded_deletions,
        skip_paths,
        expected_plan_fingerprint,
        cancel_flag,
        on_progress,
        Some(parent_run_id),
    )
}

#[allow(clippy::too_many_arguments)]
fn execute_with_endpoints_inner(
    job: &JobConfig,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
    allow_guarded_deletions: bool,
    skip_paths: &[String],
    expected_plan_fingerprint: Option<&str>,
    cancel_flag: Option<Arc<AtomicBool>>,
    on_progress: Option<ProgressCallback>,
    parent_run_id: Option<&str>,
) -> Result<ExecutionResult, EngineError> {
    let started_at_ms = Utc::now().timestamp_millis();
    let started_instant = Instant::now();
    let run_id = Uuid::new_v4().to_string();

    let ctx = match plan_with_endpoints_internal(job, source_ep, target_ep, db) {
        Ok(c) => c,
        Err(err @ EngineError::EndpointUnavailable { .. })
        | Err(err @ EngineError::IdentityMismatch { .. }) => {
            let record = RunRecord {
                id: run_id,
                job_id: job.id.clone(),
                job_name: job.name.clone(),
                mode: job.mode,
                started_at_ms,
                finished_at_ms: Utc::now().timestamp_millis(),
                status: RunStatus::TargetUnavailable,
                files_copied: 0,
                files_updated: 0,
                files_deleted: 0,
                bytes_transferred: 0,
                error_count: 1,
                message: Some(err.to_string()),
            };
            if let Some(pid) = parent_run_id {
                let _ = db.record_sub_run(&record, pid);
            } else {
                let _ = db.record_run(&record);
            }
            return Err(err);
        }
        Err(err) => return Err(err),
    };
    let mut plan = ctx.plan;
    let source_entries = ctx.source_entries;
    let target_entries = ctx.target_entries;
    let initial_baseline = ctx.baseline;
    let active_filter = ctx.filter;

    // P0-06: If this execution was confirmed from a preview, ensure the live plan still matches.
    if let Some(expected) = expected_plan_fingerprint {
        if !expected.is_empty() && plan.fingerprint != expected {
            return Err(EngineError::PlanChanged(
                "Files changed since the preview was generated. Please refresh the preview before syncing.".into(),
            ));
        }
    }

    // P0-06 & P1-14: Recompute full summary & per-side deletion safety guard after applying skip_paths.
    if !skip_paths.is_empty() {
        let skipped: HashSet<&str> = skip_paths.iter().map(String::as_str).collect();
        let target_scope = if parent_run_id.is_some() {
            job.target.path.as_str()
        } else {
            "primary"
        };
        plan.items.retain(|item| {
            let aid = synvero_core::plan_item_action_id(
                target_scope,
                item.action,
                &item.relative_path,
            );
            !skipped.contains(item.relative_path.as_str()) && !skipped.contains(aid.as_str())
        });

        let mut summary = synvero_core::PlanSummary::default();
        let mut target_deletes = 0u32;
        let mut source_deletes = 0u32;
        for item in &plan.items {
            match item.action {
                ActionKind::CopyToTarget => {
                    summary.files_to_copy += 1;
                    summary.bytes_to_transfer += item.source_size.unwrap_or(0);
                }
                ActionKind::CopyToSource => {
                    summary.files_to_copy += 1;
                    summary.bytes_to_transfer += item.target_size.unwrap_or(0);
                }
                ActionKind::UpdateTarget => {
                    summary.files_to_update += 1;
                    summary.bytes_to_transfer += item.source_size.unwrap_or(0);
                }
                ActionKind::UpdateSource => {
                    summary.files_to_update += 1;
                    summary.bytes_to_transfer += item.target_size.unwrap_or(0);
                }
                ActionKind::KeepBoth => {
                    summary.files_to_update += 1;
                    summary.bytes_to_transfer +=
                        item.source_size.unwrap_or(0) + item.target_size.unwrap_or(0);
                }
                ActionKind::RenameOnTarget => {
                    summary.files_to_rename += 1;
                }
                ActionKind::DeleteFromTarget => {
                    summary.files_to_delete += 1;
                    target_deletes += 1;
                }
                ActionKind::DeleteFromSource => {
                    summary.files_to_delete += 1;
                    source_deletes += 1;
                }
                ActionKind::Conflict => {
                    summary.conflicts_detected += 1;
                }
            }
        }
        summary.total_actions = plan.items.len() as u32;
        plan.summary = summary;
        plan.safety = evaluate_safety_per_side(
            &job.deletion_guard,
            target_deletes,
            target_entries.len(),
            source_deletes,
            source_entries.len(),
        );
    }

    let record_run_for_scope = |record: &RunRecord| {
        if let Some(pid) = parent_run_id {
            let _ = db.record_sub_run(record, pid);
        } else {
            let _ = db.record_run(record);
        }
    };

    if plan.safety.blocked && !allow_guarded_deletions {
        let record = RunRecord {
            id: run_id,
            job_id: job.id.clone(),
            job_name: job.name.clone(),
            mode: job.mode,
            started_at_ms,
            finished_at_ms: Utc::now().timestamp_millis(),
            status: RunStatus::BlockedBySafety,
            files_copied: 0,
            files_updated: 0,
            files_deleted: 0,
            bytes_transferred: 0,
            error_count: 0,
            message: Some(plan.safety.reasons.join(" ")),
        };
        record_run_for_scope(&record);
        return Err(EngineError::BlockedBySafety(plan.safety));
    }

    // P0-02: Pre-flight check that endpoints actually support the configured deletion/archiving policy
    // before any overwrite or deletion is executed.
    let target_needs_policy = plan.items.iter().any(|i| {
        matches!(
            i.action,
            ActionKind::UpdateTarget | ActionKind::DeleteFromTarget
        )
    });
    if target_needs_policy && !target_ep.supports_deletion_policy(&job.deletion_policy) {
        let err = EngineError::Storage(StorageError::Unsupported(format!(
            "Target endpoint does not support deletion/versioning policy {:?}. Switch to Permanent deletion or a supported storage backend.",
            job.deletion_policy
        )));
        let record = RunRecord {
            id: run_id,
            job_id: job.id.clone(),
            job_name: job.name.clone(),
            mode: job.mode,
            started_at_ms,
            finished_at_ms: Utc::now().timestamp_millis(),
            status: RunStatus::Failed,
            files_copied: 0,
            files_updated: 0,
            files_deleted: 0,
            bytes_transferred: 0,
            error_count: 1,
            message: Some(err.to_string()),
        };
        record_run_for_scope(&record);
        return Err(err);
    }
    let source_needs_policy = plan.items.iter().any(|i| {
        matches!(
            i.action,
            ActionKind::UpdateSource | ActionKind::DeleteFromSource
        )
    });
    if source_needs_policy && !source_ep.supports_deletion_policy(&job.deletion_policy) {
        let err = EngineError::Storage(StorageError::Unsupported(format!(
            "Source endpoint does not support deletion/versioning policy {:?}. Switch to Permanent deletion or a supported storage backend.",
            job.deletion_policy
        )));
        let record = RunRecord {
            id: run_id,
            job_id: job.id.clone(),
            job_name: job.name.clone(),
            mode: job.mode,
            started_at_ms,
            finished_at_ms: Utc::now().timestamp_millis(),
            status: RunStatus::Failed,
            files_copied: 0,
            files_updated: 0,
            files_deleted: 0,
            bytes_transferred: 0,
            error_count: 1,
            message: Some(err.to_string()),
        };
        record_run_for_scope(&record);
        return Err(err);
    }

    // P1-14: Check free disk space on each side that will actually receive bytes (including Restore/TwoWay source writes).
    if job.min_free_space_mb > 0 {
        let min_bytes = job.min_free_space_mb.saturating_mul(1024 * 1024);
        let bytes_to_target: u64 = plan
            .items
            .iter()
            .map(|i| match i.action {
                ActionKind::CopyToTarget | ActionKind::UpdateTarget => i.source_size.unwrap_or(0),
                ActionKind::KeepBoth => i.source_size.unwrap_or(0) + i.target_size.unwrap_or(0),
                _ => 0,
            })
            .sum();
        let bytes_to_source: u64 = plan
            .items
            .iter()
            .map(|i| match i.action {
                ActionKind::CopyToSource | ActionKind::UpdateSource | ActionKind::KeepBoth => {
                    i.target_size.unwrap_or(0)
                }
                _ => 0,
            })
            .sum();

        for (ep, bytes_needed) in [(target_ep, bytes_to_target), (source_ep, bytes_to_source)] {
            if bytes_needed > 0 {
                if let Some(avail) = ep.available_space_bytes() {
                    let required = bytes_needed.saturating_add(min_bytes);
                    if avail < required {
                        let err = EngineError::InsufficientDiskSpace {
                            available_mb: avail / (1024 * 1024),
                            required_mb: required.div_ceil(1024 * 1024),
                        };
                        let record = RunRecord {
                            id: run_id,
                            job_id: job.id.clone(),
                            job_name: job.name.clone(),
                            mode: job.mode,
                            started_at_ms,
                            finished_at_ms: Utc::now().timestamp_millis(),
                            status: RunStatus::Failed,
                            files_copied: 0,
                            files_updated: 0,
                            files_deleted: 0,
                            bytes_transferred: 0,
                            error_count: 1,
                            message: Some(err.to_string()),
                        };
                        record_run_for_scope(&record);
                        return Err(err);
                    }
                }
            }
        }
    }

    // N11, V07, W17 & W20: Persist resolved source/target roots, mode, and compare method,
    // clearing any unbound legacy baseline or baseline from a different endpoint/mode/compare method.
    let resolved_src = synvero_storage::resolve_endpoint_identity(&job.source.path);
    let resolved_dst = synvero_storage::resolve_endpoint_identity(&job.target.path);
    let cur_mode = sync_mode_str(job.mode);
    let cur_cmp = compare_method_str(job.compare_method);
    let binding_matches = db.get_job_binding_state(&job.id)?.is_some_and(|st| {
        st.resolved_source_root == resolved_src
            && st.resolved_target_root == resolved_dst
            && st.last_mode == cur_mode
            && st.last_compare_method == cur_cmp
    });
    if !binding_matches {
        db.clear_job_baseline(&job.id)?;
    }
    db.set_job_binding_state(
        &job.id,
        &synvero_state::JobBindingState {
            resolved_source_root: resolved_src,
            resolved_target_root: resolved_dst,
            last_mode: cur_mode.to_string(),
            last_compare_method: cur_cmp.to_string(),
        },
    )?;

    let total_files = plan.items.len() as u32;
    let total_bytes = plan.summary.bytes_to_transfer;
    if let Some(cb) = &on_progress {
        cb(SyncProgressEvent {
            job_id: job.id.clone(),
            current_file: None,
            completed_files: 0,
            total_files,
            bytes_transferred: 0,
            total_bytes,
            bytes_per_sec: 0,
            eta_secs: None,
        });
    }

    let limiter = job
        .transfer
        .bandwidth_limit_kbps
        .and_then(BandwidthLimiter::from_kbps);
    let worker_count = (job.transfer.concurrency.clamp(1, 16) as usize).min(plan.items.len().max(1));

    // Delete-before-Copy & Rename-first ordering minimizes peak disk usage during large mirrors.
    let mut ordered_items: Vec<&PlanItem> = plan.items.iter().collect();
    ordered_items.sort_by_key(|item| match item.action {
        ActionKind::RenameOnTarget => 0u8,
        ActionKind::DeleteFromTarget | ActionKind::DeleteFromSource => 1u8,
        _ => 2u8,
    });
    let queue = Mutex::new(VecDeque::from(ordered_items));
    let counters = Mutex::new(ExecutionCounters::default());
    let completed_counter = std::sync::atomic::AtomicU32::new(0);

    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            let queue_ref = &queue;
            let counters_ref = &counters;
            let completed_ref = &completed_counter;
            let limiter_clone = limiter.clone();
            let cancel_clone = cancel_flag.clone();
            let progress_clone = on_progress.clone();
            let run_id_ref = &run_id;
            let baseline_ref = &initial_baseline;
            let source_entries_ref = &source_entries;
            let target_entries_ref = &target_entries;
            scope.spawn(move || loop {
                if cancel_clone
                    .as_ref()
                    .is_some_and(|flag| flag.load(Ordering::Relaxed))
                {
                    break;
                }
                let item = {
                    let mut q = queue_ref.lock().unwrap();
                    q.pop_front()
                };
                let Some(item) = item else {
                    break;
                };
                execute_single_item(
                    run_id_ref,
                    job,
                    item,
                    source_ep,
                    target_ep,
                    db,
                    baseline_ref,
                    source_entries_ref,
                    target_entries_ref,
                    limiter_clone.as_ref(),
                    cancel_clone.as_ref(),
                    counters_ref,
                );
                let done = completed_ref.fetch_add(1, Ordering::Relaxed) + 1;
                if let Some(cb) = &progress_clone {
                    let bytes_done = counters_ref.lock().unwrap().bytes_transferred;
                    let elapsed = started_instant.elapsed().as_secs_f64().max(0.05);
                    let bps = (bytes_done as f64 / elapsed) as u64;
                    let eta_secs = if bps > 0 && total_bytes > bytes_done {
                        Some(((total_bytes - bytes_done) / bps) as u32)
                    } else {
                        None
                    };
                    cb(SyncProgressEvent {
                        job_id: job.id.clone(),
                        current_file: Some(item.relative_path.clone()),
                        completed_files: done,
                        total_files,
                        bytes_transferred: bytes_done,
                        total_bytes,
                        bytes_per_sec: bps,
                        eta_secs,
                    });
                }
            });
        }
    });

    let was_cancelled = cancel_flag
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Relaxed));

    let mut finished = counters.into_inner().unwrap();

    // P1-05 & R13: On a complete, uncancelled, error-free run without skipped items, maintain
    // baseline entries for equal unchanged files and prune entries confirmed absent on both sides,
    // NEVER pruning paths that are merely excluded by the active PathFilter.
    if !was_cancelled && finished.errors.is_empty() && skip_paths.is_empty() {
        let now_ms = Utc::now().timestamp_millis();
        let planned_paths: HashSet<&str> = plan
            .items
            .iter()
            .map(|i| i.relative_path.as_str())
            .collect();

        for (rel_path, src_entry) in &source_entries {
            if planned_paths.contains(rel_path.as_str()) {
                continue;
            }
            let Some(dst_entry) = target_entries.get(rel_path) else {
                continue;
            };
            if initial_baseline.contains_key(rel_path) {
                continue;
            }
            // W17 & W20: Never fabricate a shared baseline for divergent files skipped by AddOnly
            // or Custom rules. Only record a baseline when size AND BLAKE3 content hash are
            // positively confirmed equal on both sides.
            if src_entry.size != dst_entry.size {
                continue;
            }
            let src_hash = src_entry
                .hash
                .clone()
                .or_else(|| compute_endpoint_blake3(source_ep, rel_path));
            let dst_hash = dst_entry
                .hash
                .clone()
                .or_else(|| compute_endpoint_blake3(target_ep, rel_path));
            if src_hash.is_none() || src_hash != dst_hash {
                continue;
            }
            if let Err(err) = db.upsert_baseline_entry(
                &job.id,
                &BaselineEntry {
                    relative_path: rel_path.clone(),
                    size: src_entry.size,
                    modified_ms: src_entry.modified_ms,
                    hash: src_hash,
                    synced_at_ms: now_ms,
                },
            ) {
                finished.errors.push(RunErrorItem {
                    relative_path: rel_path.clone(),
                    message: format!("Failed to persist baseline entry: {err}"),
                });
            }
        }

        for rel_path in initial_baseline.keys() {
            if planned_paths.contains(rel_path.as_str()) || !active_filter.allows(rel_path) {
                continue;
            }
            if !source_entries.contains_key(rel_path) && !target_entries.contains_key(rel_path) {
                if let Err(err) = db.delete_baseline_entry(&job.id, rel_path) {
                    finished.errors.push(RunErrorItem {
                        relative_path: rel_path.clone(),
                        message: format!("Failed to prune deleted baseline entry: {err}"),
                    });
                }
            }
        }
    }

    let status = if was_cancelled {
        RunStatus::Cancelled
    } else if finished.errors.is_empty() {
        RunStatus::Succeeded
    } else {
        RunStatus::PartialFailure
    };

    let run = RunRecord {
        id: run_id,
        job_id: job.id.clone(),
        job_name: job.name.clone(),
        mode: job.mode,
        started_at_ms,
        finished_at_ms: Utc::now().timestamp_millis(),
        status,
        files_copied: finished.files_copied,
        files_updated: finished.files_updated,
        files_deleted: finished.files_deleted,
        bytes_transferred: finished.bytes_transferred,
        error_count: finished.errors.len() as u32,
        message: if was_cancelled {
            Some("Cancelled by user".to_string())
        } else if finished.errors.is_empty() {
            None
        } else {
            Some(format!(
                "{} file(s) failed during transfer",
                finished.errors.len()
            ))
        },
    };
    if let Some(pid) = parent_run_id {
        db.record_sub_run(&run, pid)?;
    } else {
        db.record_run(&run)?;
    }

    Ok(ExecutionResult {
        run,
        errors: finished.errors,
    })
}

fn verify_live_unchanged(
    ep: &dyn Endpoint,
    relative_path: &str,
    expected_size: Option<u64>,
    expected_modified_ms: Option<i64>,
    expected_hash: Option<&str>,
    tolerance_secs: u32,
    require_exists: bool,
) -> Result<(), StorageError> {
    let Some((live_sz, live_ms)) = ep.stat_file(relative_path)? else {
        if require_exists {
            return Err(StorageError::Io {
                path: relative_path.to_string(),
                source: std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!(
                        "File '{relative_path}' was removed after scan; aborting to preserve user deletion"
                    ),
                ),
            });
        }
        return Ok(());
    };
    let tol_ms = i64::from(tolerance_secs).max(2) * 1000;
    if let Some(exp_sz) = expected_size {
        if live_sz != exp_sz {
            return Err(StorageError::Io {
                path: relative_path.to_string(),
                source: std::io::Error::other(format!(
                    "File '{relative_path}' changed after scan (size {exp_sz} -> {live_sz}); aborting action to protect newer edit"
                )),
            });
        }
    }
    if let Some(exp_ms) = expected_modified_ms {
        if (live_ms - exp_ms).abs() > tol_ms {
            return Err(StorageError::Io {
                path: relative_path.to_string(),
                source: std::io::Error::other(format!(
                    "File '{relative_path}' modified after scan; aborting action to protect newer edit"
                )),
            });
        }
    }
    // V05, W01, W02: When a content hash was scanned (e.g. ContentHash mode or rename candidate),
    // re-verify the live BLAKE3 hash before updating, deleting, or renaming so same-size/same-mtime edits are protected.
    if let Some(exp_hash) = expected_hash {
        let live_hash = compute_endpoint_blake3(ep, relative_path);
        if live_hash.as_deref() != Some(exp_hash) {
            return Err(StorageError::Io {
                path: relative_path.to_string(),
                source: std::io::Error::other(format!(
                    "File '{relative_path}' content hash changed after scan; aborting action to protect newer edit"
                )),
            });
        }
    }
    Ok(())
}

type TransferOutcome = (u64, u64, i64, Option<String>, Option<String>);

#[allow(clippy::too_many_arguments)]
fn record_manifest_entry(
    db: &StateDb,
    counters: &Mutex<ExecutionCounters>,
    run_id: &str,
    job: &JobConfig,
    side: &str,
    side_ep: &dyn Endpoint,
    action: &str,
    relative_path: &str,
    rename_from: Option<String>,
    archive_path: Option<String>,
    new_size: Option<u64>,
    new_modified_ms: Option<i64>,
    new_hash: Option<String>,
    prior_baseline: Option<&BaselineEntry>,
    now_ms: i64,
) -> bool {
    let resolved_src = synvero_storage::resolve_endpoint_identity(&job.source.path);
    let resolved_dst = synvero_storage::resolve_endpoint_identity(&job.target.path);
    let resolved_side = if side == "source" {
        &resolved_src
    } else {
        &resolved_dst
    };
    // V10, W06 & W16: Record exact size and BLAKE3 hash of any archived backup copy in BOTH
    // `archived_versions` (for the version browser) AND `run_manifest` (for Undo). Refuse to
    // report success or prune older versions if integrity capture fails.
    let (archive_size, archive_hash) = match archive_path.as_deref() {
        Some(arch_rel) => {
            let sz = side_ep.stat_file(arch_rel).ok().flatten().map(|(s, _)| s);
            let h = compute_endpoint_blake3(side_ep, arch_rel);
            match (sz, h) {
                (Some(size), Some(hash)) => {
                    if let Err(err) = db.record_archived_version(
                        &synvero_state::ArchivedVersionRecord {
                            job_id: job.id.clone(),
                            target_root: resolved_side.clone(),
                            archive_rel_path: arch_rel.to_string(),
                            original_rel_path: relative_path.to_string(),
                            size,
                            hash: hash.clone(),
                            created_at_ms: now_ms,
                        },
                    ) {
                        counters.lock().unwrap().errors.push(RunErrorItem {
                            relative_path: relative_path.to_string(),
                            message: format!("Failed to persist archived version checksum: {err}"),
                        });
                        return false;
                    }
                    (Some(size), Some(hash))
                }
                _ => {
                    counters.lock().unwrap().errors.push(RunErrorItem {
                        relative_path: relative_path.to_string(),
                        message: format!(
                            "Failed to capture integrity checksum for archive copy '{arch_rel}'"
                        ),
                    });
                    return false;
                }
            }
        }
        None => (None, None),
    };
    let entry = synvero_state::RunManifestEntry {
        id: 0,
        run_id: run_id.to_string(),
        job_id: job.id.clone(),
        side: side.to_string(),
        action: action.to_string(),
        relative_path: relative_path.to_string(),
        rename_from,
        archive_path,
        archive_size,
        archive_hash,
        new_size,
        new_modified_ms,
        new_hash,
        undone: false,
        source_root: resolved_src,
        target_root: resolved_dst,
        source_marker_id: job.source.expected_marker_id.clone(),
        target_marker_id: job.target.expected_marker_id.clone(),
        prior_baseline_size: prior_baseline.map(|b| b.size),
        prior_baseline_modified_ms: prior_baseline.map(|b| b.modified_ms),
        prior_baseline_hash: prior_baseline.and_then(|b| b.hash.clone()),
    };
    if let Err(err) = db.insert_run_manifest_entry(&entry) {
        counters.lock().unwrap().errors.push(RunErrorItem {
            relative_path: relative_path.to_string(),
            message: format!("Failed to persist run manifest entry: {err}"),
        });
        return false;
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn execute_single_item(
    run_id: &str,
    job: &JobConfig,
    item: &PlanItem,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
    initial_baseline: &BTreeMap<String, BaselineEntry>,
    source_entries: &BTreeMap<String, FileEntry>,
    target_entries: &BTreeMap<String, FileEntry>,
    limiter: Option<&Arc<BandwidthLimiter>>,
    cancel_flag: Option<&Arc<AtomicBool>>,
    counters: &Mutex<ExecutionCounters>,
) {
    let now_ms = Utc::now().timestamp_millis();
    let prior_bl = initial_baseline.get(&item.relative_path);
    match item.action {
        ActionKind::CopyToTarget | ActionKind::UpdateTarget => {
            let is_update = item.action == ActionKind::UpdateTarget;
            let src_hash = source_entries
                .get(&item.relative_path)
                .and_then(|e| e.hash.as_deref());
            let dst_hash = target_entries
                .get(&item.relative_path)
                .and_then(|e| e.hash.as_deref());
            let op = || -> Result<TransferOutcome, StorageError> {
                // W01, W03: Verify live destination still matches the planned state before updating.
                if is_update {
                    verify_live_unchanged(
                        target_ep,
                        &item.relative_path,
                        item.target_size,
                        item.target_modified_ms,
                        dst_hash,
                        job.timestamp_tolerance_secs,
                        true,
                    )?;
                }
                // W02, W04, W09: Verify live source still matches the planned state BEFORE archiving.
                verify_live_unchanged(
                    source_ep,
                    &item.relative_path,
                    item.source_size,
                    item.source_modified_ms,
                    src_hash,
                    job.timestamp_tolerance_secs,
                    true,
                )?;
                // W09: Archive without pruning so a failed transfer never removes the previous version.
                let archived_rel = if is_update {
                    target_ep.archive_without_pruning(&item.relative_path, &job.deletion_policy)?
                } else {
                    None
                };
                match transfer_file_with_options_verified(
                    source_ep,
                    target_ep,
                    &item.relative_path,
                    is_update,
                    item.source_size,
                    src_hash,
                    job,
                    limiter.cloned(),
                    cancel_flag.cloned(),
                ) {
                    Ok((bytes_written, file_size, modified_ms, hash)) => {
                        Ok((bytes_written, file_size, modified_ms, hash, archived_rel))
                    }
                    Err(err) => {
                        if let Some(ref arch_rel) = archived_rel {
                            let _ = target_ep.delete_file(arch_rel);
                        }
                        Err(err)
                    }
                }
            };
            match run_with_retry(&job.transfer, cancel_flag, op) {
                Ok((bytes_written, file_size, modified_ms, hash, archived_rel)) => {
                    let manifest_ok = record_manifest_entry(
                        db,
                        counters,
                        run_id,
                        job,
                        "target",
                        target_ep,
                        if is_update {
                            "update_target"
                        } else {
                            "copy_to_target"
                        },
                        &item.relative_path,
                        None,
                        archived_rel,
                        Some(file_size),
                        Some(modified_ms),
                        hash.clone(),
                        prior_bl,
                        now_ms,
                    );
                    if !manifest_ok {
                        return;
                    }
                    if let Err(err) = db.upsert_baseline_entry(
                        &job.id,
                        &BaselineEntry {
                            relative_path: item.relative_path.clone(),
                            size: file_size,
                            modified_ms,
                            hash,
                            synced_at_ms: now_ms,
                        },
                    ) {
                        counters.lock().unwrap().errors.push(RunErrorItem {
                            relative_path: item.relative_path.clone(),
                            message: format!("Failed to persist baseline state: {err}"),
                        });
                        return;
                    }
                    // W09: Prune older versions ONLY after replacement AND DB persistence succeed.
                    if is_update {
                        let _ = target_ep
                            .prune_archived_versions(&item.relative_path, &job.deletion_policy);
                    }
                    let mut c = counters.lock().unwrap();
                    c.bytes_transferred += bytes_written;
                    if is_update {
                        c.files_updated += 1;
                    } else {
                        c.files_copied += 1;
                    }
                }
                Err(err) => {
                    counters.lock().unwrap().errors.push(RunErrorItem {
                        relative_path: item.relative_path.clone(),
                        message: err.to_string(),
                    });
                }
            }
        }
        ActionKind::DeleteFromTarget => {
            let expected_hash = target_entries
                .get(&item.relative_path)
                .and_then(|e| e.hash.as_deref());
            let op = || -> Result<Option<String>, StorageError> {
                // P1-22 & V05: Verify target file (size, mtime, and hash) was not modified after scan before deleting.
                verify_live_unchanged(
                    target_ep,
                    &item.relative_path,
                    item.target_size,
                    item.target_modified_ms,
                    expected_hash,
                    job.timestamp_tolerance_secs,
                    false,
                )?;
                let archived_rel =
                    target_ep.archive_without_pruning(&item.relative_path, &job.deletion_policy)?;
                if !matches!(job.deletion_policy, DeletionPolicy::RecycleBin) {
                    if let Err(err) = target_ep.delete_file(&item.relative_path) {
                        if let Some(ref arch_rel) = archived_rel {
                            let _ = target_ep.delete_file(arch_rel);
                        }
                        return Err(err);
                    }
                }
                Ok(archived_rel)
            };
            match run_with_retry(&job.transfer, cancel_flag, op) {
                Ok(archived_rel) => {
                    let manifest_ok = record_manifest_entry(
                        db,
                        counters,
                        run_id,
                        job,
                        "target",
                        target_ep,
                        "delete_from_target",
                        &item.relative_path,
                        None,
                        archived_rel,
                        None,
                        None,
                        None,
                        prior_bl,
                        now_ms,
                    );
                    if !manifest_ok {
                        return;
                    }
                    if let Err(err) = db.delete_baseline_entry(&job.id, &item.relative_path) {
                        counters.lock().unwrap().errors.push(RunErrorItem {
                            relative_path: item.relative_path.clone(),
                            message: format!("Failed to remove baseline entry: {err}"),
                        });
                        return;
                    }
                    let _ = target_ep
                        .prune_archived_versions(&item.relative_path, &job.deletion_policy);
                    counters.lock().unwrap().files_deleted += 1;
                }
                Err(err) => {
                    counters.lock().unwrap().errors.push(RunErrorItem {
                        relative_path: item.relative_path.clone(),
                        message: err.to_string(),
                    });
                }
            }
        }
        ActionKind::CopyToSource | ActionKind::UpdateSource => {
            let is_update = item.action == ActionKind::UpdateSource;
            let src_hash = source_entries
                .get(&item.relative_path)
                .and_then(|e| e.hash.as_deref());
            let dst_hash = target_entries
                .get(&item.relative_path)
                .and_then(|e| e.hash.as_deref());
            let op = || -> Result<TransferOutcome, StorageError> {
                // W01, W03: Verify live source (destination of this reverse copy) is unchanged.
                if is_update {
                    verify_live_unchanged(
                        source_ep,
                        &item.relative_path,
                        item.source_size,
                        item.source_modified_ms,
                        src_hash,
                        job.timestamp_tolerance_secs,
                        true,
                    )?;
                }
                // W02, W04, W09: Verify live target (sender of this reverse copy) is unchanged BEFORE archiving.
                verify_live_unchanged(
                    target_ep,
                    &item.relative_path,
                    item.target_size,
                    item.target_modified_ms,
                    dst_hash,
                    job.timestamp_tolerance_secs,
                    true,
                )?;
                let archived_rel = if is_update {
                    source_ep.archive_without_pruning(&item.relative_path, &job.deletion_policy)?
                } else {
                    None
                };
                match transfer_file_with_options_verified(
                    target_ep,
                    source_ep,
                    &item.relative_path,
                    is_update,
                    item.target_size,
                    dst_hash,
                    job,
                    limiter.cloned(),
                    cancel_flag.cloned(),
                ) {
                    Ok((bytes_written, file_size, modified_ms, hash)) => {
                        Ok((bytes_written, file_size, modified_ms, hash, archived_rel))
                    }
                    Err(err) => {
                        if let Some(ref arch_rel) = archived_rel {
                            let _ = source_ep.delete_file(arch_rel);
                        }
                        Err(err)
                    }
                }
            };
            match run_with_retry(&job.transfer, cancel_flag, op) {
                Ok((bytes_written, file_size, modified_ms, hash, archived_rel)) => {
                    let manifest_ok = record_manifest_entry(
                        db,
                        counters,
                        run_id,
                        job,
                        "source",
                        source_ep,
                        if is_update {
                            "update_source"
                        } else {
                            "copy_to_source"
                        },
                        &item.relative_path,
                        None,
                        archived_rel,
                        Some(file_size),
                        Some(modified_ms),
                        hash.clone(),
                        prior_bl,
                        now_ms,
                    );
                    if !manifest_ok {
                        return;
                    }
                    if let Err(err) = db.upsert_baseline_entry(
                        &job.id,
                        &BaselineEntry {
                            relative_path: item.relative_path.clone(),
                            size: file_size,
                            modified_ms,
                            hash,
                            synced_at_ms: now_ms,
                        },
                    ) {
                        counters.lock().unwrap().errors.push(RunErrorItem {
                            relative_path: item.relative_path.clone(),
                            message: format!("Failed to persist baseline state: {err}"),
                        });
                        return;
                    }
                    if is_update {
                        let _ = source_ep
                            .prune_archived_versions(&item.relative_path, &job.deletion_policy);
                    }
                    let mut c = counters.lock().unwrap();
                    c.bytes_transferred += bytes_written;
                    if is_update {
                        c.files_updated += 1;
                    } else {
                        c.files_copied += 1;
                    }
                }
                Err(err) => {
                    counters.lock().unwrap().errors.push(RunErrorItem {
                        relative_path: item.relative_path.clone(),
                        message: err.to_string(),
                    });
                }
            }
        }
        ActionKind::RenameOnTarget => {
            if let Some(from) = &item.from_relative_path {
                let old_entry = target_entries.get(from);
                let op = || -> Result<(), StorageError> {
                    // V04: Re-verify the old file on target was not modified after scan, and
                    // rename atomically WITHOUT replacing any late file created at the new path.
                    if let Some(old) = old_entry {
                        verify_live_unchanged(
                            target_ep,
                            from,
                            Some(old.size),
                            Some(old.modified_ms),
                            old.hash.as_deref(),
                            job.timestamp_tolerance_secs,
                            true,
                        )?;
                    }
                    target_ep.rename_file_exclusive(from, &item.relative_path)
                };
                match run_with_retry(&job.transfer, cancel_flag, op) {
                    Ok(()) => {
                        let hash = compute_endpoint_blake3(source_ep, &item.relative_path);
                        let manifest_ok = record_manifest_entry(
                            db,
                            counters,
                            run_id,
                            job,
                            "target",
                            target_ep,
                            "rename_on_target",
                            &item.relative_path,
                            Some(from.clone()),
                            None,
                            item.source_size,
                            item.source_modified_ms,
                            hash.clone(),
                            initial_baseline.get(from),
                            now_ms,
                        );
                        if !manifest_ok {
                            return;
                        }
                        if let Err(err) = db.delete_baseline_entry(&job.id, from) {
                            counters.lock().unwrap().errors.push(RunErrorItem {
                                relative_path: item.relative_path.clone(),
                                message: format!("Failed to remove renamed baseline entry: {err}"),
                            });
                            return;
                        }
                        if let Err(err) = db.upsert_baseline_entry(
                            &job.id,
                            &BaselineEntry {
                                relative_path: item.relative_path.clone(),
                                size: item.source_size.unwrap_or(0),
                                modified_ms: item.source_modified_ms.unwrap_or(now_ms),
                                hash,
                                synced_at_ms: now_ms,
                            },
                        ) {
                            counters.lock().unwrap().errors.push(RunErrorItem {
                                relative_path: item.relative_path.clone(),
                                message: format!("Failed to persist renamed baseline entry: {err}"),
                            });
                            return;
                        }
                        counters.lock().unwrap().files_updated += 1;
                    }
                    Err(err) => {
                        counters.lock().unwrap().errors.push(RunErrorItem {
                            relative_path: item.relative_path.clone(),
                            message: err.to_string(),
                        });
                    }
                }
            }
        }
        ActionKind::DeleteFromSource => {
            let expected_hash = source_entries
                .get(&item.relative_path)
                .and_then(|e| e.hash.as_deref());
            let op = || -> Result<Option<String>, StorageError> {
                // P1-22 & V05: Verify source file (size, mtime, and hash) was not modified after scan before deleting.
                verify_live_unchanged(
                    source_ep,
                    &item.relative_path,
                    item.source_size,
                    item.source_modified_ms,
                    expected_hash,
                    job.timestamp_tolerance_secs,
                    false,
                )?;
                let archived_rel =
                    source_ep.archive_without_pruning(&item.relative_path, &job.deletion_policy)?;
                if !matches!(job.deletion_policy, DeletionPolicy::RecycleBin) {
                    if let Err(err) = source_ep.delete_file(&item.relative_path) {
                        if let Some(ref arch_rel) = archived_rel {
                            let _ = source_ep.delete_file(arch_rel);
                        }
                        return Err(err);
                    }
                }
                Ok(archived_rel)
            };
            match run_with_retry(&job.transfer, cancel_flag, op) {
                Ok(archived_rel) => {
                    let manifest_ok = record_manifest_entry(
                        db,
                        counters,
                        run_id,
                        job,
                        "source",
                        source_ep,
                        "delete_from_source",
                        &item.relative_path,
                        None,
                        archived_rel,
                        None,
                        None,
                        None,
                        prior_bl,
                        now_ms,
                    );
                    if !manifest_ok {
                        return;
                    }
                    if let Err(err) = db.delete_baseline_entry(&job.id, &item.relative_path) {
                        counters.lock().unwrap().errors.push(RunErrorItem {
                            relative_path: item.relative_path.clone(),
                            message: format!("Failed to remove baseline entry: {err}"),
                        });
                        return;
                    }
                    let _ = source_ep
                        .prune_archived_versions(&item.relative_path, &job.deletion_policy);
                    counters.lock().unwrap().files_deleted += 1;
                }
                Err(err) => {
                    counters.lock().unwrap().errors.push(RunErrorItem {
                        relative_path: item.relative_path.clone(),
                        message: err.to_string(),
                    });
                }
            }
        }
        ActionKind::KeepBoth => {
            type KeepBothResult = (u64, i64, String, String, u64, i64, String);
            let src_hash = source_entries
                .get(&item.relative_path)
                .and_then(|e| e.hash.as_deref());
            let dst_hash = target_entries
                .get(&item.relative_path)
                .and_then(|e| e.hash.as_deref());
            let op = || -> Result<KeepBothResult, StorageError> {
                verify_live_unchanged(
                    source_ep,
                    &item.relative_path,
                    item.source_size,
                    item.source_modified_ms,
                    src_hash,
                    job.timestamp_tolerance_secs,
                    true,
                )?;
                verify_live_unchanged(
                    target_ep,
                    &item.relative_path,
                    item.target_size,
                    item.target_modified_ms,
                    dst_hash,
                    job.timestamp_tolerance_secs,
                    true,
                )?;
                let copy_path = conflict_copy_path(&item.relative_path);
                let (t_bytes, t_mtime, t_hash) = copy_between_to_path_verified(
                    target_ep,
                    source_ep,
                    &item.relative_path,
                    &copy_path,
                    item.target_size,
                    dst_hash,
                    true,
                    limiter.cloned(),
                    cancel_flag.cloned(),
                )?;
                let _ = copy_between_to_path_verified(
                    target_ep,
                    target_ep,
                    &item.relative_path,
                    &copy_path,
                    item.target_size,
                    dst_hash,
                    true,
                    limiter.cloned(),
                    cancel_flag.cloned(),
                )?;
                let (s_bytes, s_mtime, s_hash) = copy_between_to_path_verified(
                    source_ep,
                    target_ep,
                    &item.relative_path,
                    &item.relative_path,
                    item.source_size,
                    src_hash,
                    false,
                    limiter.cloned(),
                    cancel_flag.cloned(),
                )?;
                Ok((s_bytes, s_mtime, s_hash, copy_path, t_bytes, t_mtime, t_hash))
            };
            match run_with_retry(&job.transfer, cancel_flag, op) {
                Ok((s_bytes, s_mtime, s_hash, copy_path, t_bytes, t_mtime, t_hash)) => {
                    if let Err(err) = db.upsert_baseline_entry(
                        &job.id,
                        &BaselineEntry {
                            relative_path: item.relative_path.clone(),
                            size: s_bytes,
                            modified_ms: s_mtime,
                            hash: Some(s_hash),
                            synced_at_ms: now_ms,
                        },
                    ) {
                        counters.lock().unwrap().errors.push(RunErrorItem {
                            relative_path: item.relative_path.clone(),
                            message: format!("Failed to persist baseline state: {err}"),
                        });
                        return;
                    }
                    if let Err(err) = db.upsert_baseline_entry(
                        &job.id,
                        &BaselineEntry {
                            relative_path: copy_path,
                            size: t_bytes,
                            modified_ms: t_mtime,
                            hash: Some(t_hash),
                            synced_at_ms: now_ms,
                        },
                    ) {
                        counters.lock().unwrap().errors.push(RunErrorItem {
                            relative_path: item.relative_path.clone(),
                            message: format!("Failed to persist conflict-copy baseline state: {err}"),
                        });
                        return;
                    }
                    let mut c = counters.lock().unwrap();
                    c.bytes_transferred += s_bytes + t_bytes;
                    c.files_updated += 1;
                }
                Err(err) => {
                    counters.lock().unwrap().errors.push(RunErrorItem {
                        relative_path: item.relative_path.clone(),
                        message: err.to_string(),
                    });
                }
            }
        }
        ActionKind::Conflict => {
            // W05: Always snapshot BLAKE3 content hashes on both sides so manual conflict
            // resolution rejects equal-length same-mtime edits made after detection.
            let source_hash = if item.source_size.is_some() {
                source_entries
                    .get(&item.relative_path)
                    .and_then(|e| e.hash.clone())
                    .or_else(|| compute_endpoint_blake3(source_ep, &item.relative_path))
            } else {
                None
            };
            let target_hash = if item.target_size.is_some() {
                target_entries
                    .get(&item.relative_path)
                    .and_then(|e| e.hash.clone())
                    .or_else(|| compute_endpoint_blake3(target_ep, &item.relative_path))
            } else {
                None
            };
            let record = ConflictRecord {
                id: Uuid::new_v4().to_string(),
                job_id: job.id.clone(),
                job_name: job.name.clone(),
                relative_path: item.relative_path.clone(),
                kind: item.conflict_kind.unwrap_or(ConflictKind::BothModified),
                source_size: item.source_size,
                source_modified_ms: item.source_modified_ms,
                target_size: item.target_size,
                target_modified_ms: item.target_modified_ms,
                source_hash,
                target_hash,
                detected_at_ms: now_ms,
            };
            if let Err(err) = db.upsert_conflict(&record) {
                counters.lock().unwrap().errors.push(RunErrorItem {
                    relative_path: item.relative_path.clone(),
                    message: format!("Failed to record conflict in state DB: {err}"),
                });
            }
        }
    }
}

/// P1-07: Millisecond timestamp + unique 4-char suffix prevents collisions when resolving
/// multiple conflicts within the same second.
pub fn conflict_copy_path(relative_path: &str) -> String {
    let stamp = Utc::now().format("%Y%m%d-%H%M%S-%3f");
    let suffix = &Uuid::new_v4().simple().to_string()[..4];
    let (dir, name) = match relative_path.rsplit_once('/') {
        Some((d, f)) => (Some(d), f),
        None => (None, relative_path),
    };
    let copy_name = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => {
            format!("{stem}.conflict-{stamp}-{suffix}.{ext}")
        }
        _ => format!("{name}.conflict-{stamp}-{suffix}"),
    };
    match dir {
        Some(d) => format!("{d}/{copy_name}"),
        None => copy_name,
    }
}

struct CancellableReader<R> {
    inner: R,
    cancel_flag: Option<Arc<AtomicBool>>,
}

impl<R: Read> Read for CancellableReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self
            .cancel_flag
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            // R11: NEVER return ErrorKind::Interrupted because std::io::copy automatically
            // retries Interrupted in a loop; use ErrorKind::Other for immediate terminal stop.
            return Err(std::io::Error::other("sync cancelled by user"));
        }
        self.inner.read(buf)
    }
}

struct HashingReader<R> {
    inner: R,
    hasher: blake3::Hasher,
}

impl<R: Read> HashingReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            hasher: blake3::Hasher::new(),
        }
    }

    fn finalize_hex(self) -> String {
        self.hasher.finalize().to_hex().to_string()
    }
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.hasher.update(&buf[..n]);
        }
        Ok(n)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn copy_between_to_path_verified(
    from: &dyn Endpoint,
    to: &dyn Endpoint,
    src_relative_path: &str,
    dst_relative_path: &str,
    expected_size: Option<u64>,
    expected_hash: Option<&str>,
    exclusive_new: bool,
    limiter: Option<Arc<BandwidthLimiter>>,
    cancel_flag: Option<Arc<AtomicBool>>,
) -> Result<(u64, i64, String), StorageError> {
    let (reader, modified_ms) = from.open_read(src_relative_path)?;
    let cancellable = CancellableReader {
        inner: reader,
        cancel_flag,
    };
    let throttled = ThrottledReader::new(cancellable, limiter);
    let mut hashing = HashingReader::new(throttled);
    let (bytes, staged_hash) = to.write_staged_verified(
        dst_relative_path,
        &mut hashing,
        modified_ms,
        expected_size,
        expected_hash,
        !exclusive_new,
    )?;
    let hash_hex = hashing.finalize_hex();
    if staged_hash != hash_hex {
        return Err(StorageError::Io {
            path: dst_relative_path.to_string(),
            source: std::io::Error::other(format!(
                "Staged BLAKE3 mismatch for '{dst_relative_path}' (stream {hash_hex}, staged {staged_hash})"
            )),
        });
    }
    Ok((bytes, modified_ms, hash_hex))
}

#[allow(dead_code)]
pub(crate) fn copy_between_to_path_cancellable(
    from: &dyn Endpoint,
    to: &dyn Endpoint,
    src_relative_path: &str,
    dst_relative_path: &str,
    limiter: Option<Arc<BandwidthLimiter>>,
    cancel_flag: Option<Arc<AtomicBool>>,
) -> Result<(u64, i64, String), StorageError> {
    copy_between_to_path_verified(
        from,
        to,
        src_relative_path,
        dst_relative_path,
        None,
        None,
        false,
        limiter,
        cancel_flag,
    )
}

#[allow(dead_code)]
pub(crate) fn copy_between_to_path(
    from: &dyn Endpoint,
    to: &dyn Endpoint,
    src_relative_path: &str,
    dst_relative_path: &str,
    limiter: Option<Arc<BandwidthLimiter>>,
) -> Result<(u64, i64, String), StorageError> {
    copy_between_to_path_cancellable(from, to, src_relative_path, dst_relative_path, limiter, None)
}

#[allow(dead_code)]
pub(crate) fn copy_between(
    from: &dyn Endpoint,
    to: &dyn Endpoint,
    relative_path: &str,
    limiter: Option<Arc<BandwidthLimiter>>,
) -> Result<(u64, i64, String), StorageError> {
    copy_between_to_path(from, to, relative_path, relative_path, limiter)
}

/// Transfers a single file with support for:
/// 1. `SymlinkPolicy::CopyLink`: recreates symbolic links directly instead of copying target bytes.
/// 2. Block-level BLAKE3 delta sync for existing local/SMB files >= 4 MiB when unthrottled.
/// 3. `preserve_permissions`: propagates POSIX mode bits (Unix) or read-only flags (Windows).
///
/// Returns `(bytes_written_on_wire, final_file_size, modified_ms, optional_blake3_hash)`.
/// Preserves the 8-argument signature used by regression suites (`review_transfer.rs`).
#[allow(dead_code, clippy::too_many_arguments)]
fn transfer_file_with_options(
    from: &dyn Endpoint,
    to: &dyn Endpoint,
    relative_path: &str,
    is_update: bool,
    expected_size: Option<u64>,
    job: &JobConfig,
    limiter: Option<Arc<BandwidthLimiter>>,
    cancel_flag: Option<Arc<AtomicBool>>,
) -> Result<(u64, u64, i64, Option<String>), StorageError> {
    transfer_file_with_options_verified(
        from,
        to,
        relative_path,
        is_update,
        expected_size,
        None,
        job,
        limiter,
        cancel_flag,
    )
}

#[allow(clippy::too_many_arguments)]
fn transfer_file_with_options_verified(
    from: &dyn Endpoint,
    to: &dyn Endpoint,
    relative_path: &str,
    is_update: bool,
    expected_size: Option<u64>,
    expected_hash: Option<&str>,
    job: &JobConfig,
    limiter: Option<Arc<BandwidthLimiter>>,
    cancel_flag: Option<Arc<AtomicBool>>,
) -> Result<(u64, u64, i64, Option<String>), StorageError> {
    if job.symlink_policy == synvero_core::SymlinkPolicy::CopyLink {
        if let Some(link_target) = from.read_symlink(relative_path)? {
            if !is_update {
                to.write_symlink_exclusive(relative_path, &link_target)?;
            } else {
                to.write_symlink(relative_path, &link_target)?;
            }
            return Ok((0, 0, Utc::now().timestamp_millis(), None));
        }
    }

    if is_update && limiter.is_none() {
        if let (Some(src_path), Some(dst_path)) = (
            from.local_file_path(relative_path),
            to.local_file_path(relative_path),
        ) {
            if let (Ok(src_meta), Ok(dst_meta)) = (
                std::fs::symlink_metadata(&src_path),
                std::fs::symlink_metadata(&dst_path),
            ) {
                if src_meta.is_file()
                    && dst_meta.is_file()
                    && src_meta.len() >= crate::delta::DELTA_MIN_FILE_BYTES
                {
                    // R06: Verify source size matches planned scan BEFORE running delta sync.
                    if let Some(exp) = expected_size {
                        if src_meta.len() != exp {
                            return Err(StorageError::Io {
                                path: relative_path.to_string(),
                                source: std::io::Error::other(format!(
                                    "Source file '{relative_path}' changed size before delta sync (expected {exp} bytes, actual {} bytes)",
                                    src_meta.len()
                                )),
                            });
                        }
                    }
                    match crate::delta::sync_file_delta_verified(
                        &src_path,
                        &dst_path,
                        crate::delta::DEFAULT_BLOCK_SIZE,
                        expected_hash,
                        cancel_flag.as_deref(),
                    ) {
                        Ok(stats) => {
                            tracing::debug!(
                                path = %relative_path,
                                total_blocks = stats.total_blocks,
                                changed_blocks = stats.changed_blocks,
                                bytes_written = stats.bytes_written,
                                bytes_saved = stats.bytes_saved,
                                "Block-level delta sync applied"
                            );
                            if job.preserve_permissions {
                                if let Some(mode) = from.read_permissions(relative_path)? {
                                    to.write_permissions(relative_path, mode)?;
                                }
                            }
                            let modified_ms = src_meta
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|d| d.as_millis() as i64)
                                .unwrap_or_else(|| Utc::now().timestamp_millis());
                            return Ok((
                                stats.bytes_written,
                                src_meta.len(),
                                modified_ms,
                                Some(stats.content_hash),
                            ));
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            if msg.contains("sync cancelled by user")
                                || msg.contains("size mismatch")
                                || msg.contains("content hash changed")
                            {
                                return Err(StorageError::Io {
                                    path: relative_path.to_string(),
                                    source: err,
                                });
                            }
                            tracing::debug!(
                                path = %relative_path,
                                error = %err,
                                "Delta sync fallback to atomic full copy"
                            );
                        }
                    }
                }
            }
        }
    }

    // R06, N05, V03 & W02: Stage bytes and verify BOTH expected_size and expected_hash BEFORE
    // publishing; use atomic exclusive creation for every brand-new file (`!is_update`) across
    // all sync modes so a file created after scan is NEVER overwritten silently.
    let exclusive_new = !is_update;
    let (bytes, modified_ms, hash_hex) = copy_between_to_path_verified(
        from,
        to,
        relative_path,
        relative_path,
        expected_size,
        expected_hash,
        exclusive_new,
        limiter,
        cancel_flag,
    )?;

    if let Ok(Some((post_sz, post_ms))) = from.stat_file(relative_path) {
        let tol_ms = i64::from(job.timestamp_tolerance_secs).max(2) * 1000;
        if post_sz != bytes || (post_ms - modified_ms).abs() > tol_ms {
            return Err(StorageError::Io {
                path: relative_path.to_string(),
                source: std::io::Error::other(format!(
                    "Source file '{relative_path}' was modified while copying (post-copy check failed)"
                )),
            });
        }
    }

    // P2-03: Surface permission preservation failures instead of silently discarding them.
    if job.preserve_permissions {
        if let Some(mode) = from.read_permissions(relative_path)? {
            to.write_permissions(relative_path, mode)?;
        }
    }
    Ok((bytes, bytes, modified_ms, Some(hash_hex)))
}

fn is_retryable(err: &StorageError) -> bool {
    match err {
        StorageError::Io { source, .. } => {
            if source.to_string().contains("sync cancelled by user") {
                return false;
            }
            if matches!(
                source.kind(),
                ErrorKind::PermissionDenied
                    | ErrorKind::WouldBlock
                    | ErrorKind::Interrupted
                    | ErrorKind::TimedOut
            ) {
                return true;
            }
            // Windows ERROR_SHARING_VIOLATION (32) and ERROR_LOCK_VIOLATION (33)
            matches!(source.raw_os_error(), Some(32) | Some(33))
        }
        _ => false,
    }
}

fn run_with_retry<T, F>(
    transfer: &TransferConfig,
    cancel_flag: Option<&Arc<AtomicBool>>,
    mut op: F,
) -> Result<T, StorageError>
where
    F: FnMut() -> Result<T, StorageError>,
{
    let mut attempt = 0u32;
    loop {
        if cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(StorageError::Io {
                path: "<cancelled>".into(),
                source: std::io::Error::new(ErrorKind::Interrupted, "sync cancelled by user"),
            });
        }
        match op() {
            Ok(val) => return Ok(val),
            Err(err)
                if attempt < transfer.max_retries
                    && is_retryable(&err)
                    && !cancel_flag.is_some_and(|flag| flag.load(Ordering::Relaxed)) =>
            {
                let factor = 1u64.checked_shl(attempt.min(5)).unwrap_or(32);
                let delay = Duration::from_millis(transfer.retry_delay_ms.saturating_mul(factor));
                std::thread::sleep(delay);
                attempt += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synvero_core::{DeletionGuardConfig, EndpointConfig, FilterConfig, SyncMode};
    use synvero_storage::MockEndpoint;

    fn test_job(mode: SyncMode, require_marker: bool) -> JobConfig {
        JobConfig {
            id: "job-test".into(),
            name: "Test Job".into(),
            source: EndpointConfig {
                path: "/src".into(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: EndpointConfig {
                path: "/dst".into(),
                expected_marker_id: require_marker.then(|| "nas-expected".into()),
                require_marker,
            },
            extra_targets: Vec::new(),
            mode,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: FilterConfig::default(),
            deletion_guard: DeletionGuardConfig::default(),
            deletion_policy: DeletionPolicy::default(),
            transfer: TransferConfig::default(),
            trigger: synvero_core::TriggerConfig::default(),
            conflict_policy: synvero_core::ConflictPolicy::default(),
            hooks: synvero_core::HooksConfig::default(),
            min_free_space_mb: 0,
            detect_renames: true,
            app_exit_process: None,
            trigger_on_resume: false,
            pause_on_battery: false,
            timestamp_tolerance_secs: 2,
            enabled: true,
        }
    }

    #[test]
    fn offline_target_aborts_without_touching_files() {
        let src = MockEndpoint::new();
        let dst = MockEndpoint::new();
        src.insert_file("a.txt", b"data".to_vec(), 10_000);
        dst.set_available(false);

        let db = StateDb::open_in_memory().unwrap();
        let err = execute_with_endpoints(&test_job(SyncMode::Mirror, false), &src, &dst, &db, false)
            .unwrap_err();
        assert!(matches!(err, EngineError::EndpointUnavailable { side: "target", .. }));
        assert_eq!(
            db.last_run_for_job("job-test").unwrap().unwrap().status,
            RunStatus::TargetUnavailable
        );
    }

    #[test]
    fn executes_parallel_updates_and_records_baseline() {
        let src = MockEndpoint::new();
        let dst = MockEndpoint::new();
        dst.init_marker("nas-expected").unwrap();

        for i in 0..20 {
            src.insert_file(&format!("docs/file_{i}.txt"), format!("payload-{i}").into_bytes(), 50_000);
        }

        let db = StateDb::open_in_memory().unwrap();
        let res = execute_with_endpoints(&test_job(SyncMode::Update, true), &src, &dst, &db, false)
            .unwrap();
        assert_eq!(res.run.status, RunStatus::Succeeded);
        assert_eq!(res.run.files_copied, 20);
        assert_eq!(dst.get_file("docs/file_0.txt").unwrap(), b"payload-0");
        assert_eq!(db.load_baseline("job-test").unwrap().len(), 20);
    }

    #[test]
    fn delta_sync_activates_automatically_for_large_local_updates() {
        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();

        let total_size = 5 * 1024 * 1024; // 5 MiB (> 4 MiB threshold)
        let mut payload = vec![0x33u8; total_size];
        let src_file = src_dir.path().join("disk.img");
        let dst_file = dst_dir.path().join("disk.img");
        std::fs::write(&dst_file, &payload).unwrap();

        // Modify only 1 byte in block #2 (offset 2 MiB) and advance mtime
        payload[2 * 1024 * 1024 + 42] = 0xAA;
        std::fs::write(&src_file, &payload).unwrap();
        let future = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .open(&src_file)
            .unwrap()
            .set_modified(future);

        let src_ep = synvero_storage::LocalEndpoint::new(src_dir.path());
        let dst_ep = synvero_storage::LocalEndpoint::new(dst_dir.path());
        let db = StateDb::open_in_memory().unwrap();
        let res = execute_with_endpoints(
            &test_job(SyncMode::Update, false),
            &src_ep,
            &dst_ep,
            &db,
            false,
        )
        .unwrap();

        assert_eq!(res.run.status, RunStatus::Succeeded);
        assert_eq!(res.run.files_updated, 1);
        // Only 1 changed 1 MiB block should have been written instead of all 5 MiB.
        assert_eq!(res.run.bytes_transferred, 1024 * 1024);
        assert_eq!(std::fs::read(&dst_file).unwrap(), payload);
        let baseline = db.load_baseline("job-test").unwrap();
        assert_eq!(baseline.get("disk.img").unwrap().size, total_size as u64);
    }

    #[cfg(unix)]
    #[test]
    fn copylink_and_permissions_preserved() {
        use std::os::unix::fs::PermissionsExt;

        let src_dir = tempfile::tempdir().unwrap();
        let dst_dir = tempfile::tempdir().unwrap();

        let script = src_dir.path().join("run.sh");
        std::fs::write(&script, b"#!/bin/sh\necho hi\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let link = src_dir.path().join("latest.sh");
        std::os::unix::fs::symlink("run.sh", &link).unwrap();

        let mut job = test_job(SyncMode::Update, false);
        job.symlink_policy = synvero_core::SymlinkPolicy::CopyLink;
        job.preserve_permissions = true;

        let src_ep = synvero_storage::LocalEndpoint::new(src_dir.path())
            .with_symlink_policy(synvero_core::SymlinkPolicy::CopyLink);
        let dst_ep = synvero_storage::LocalEndpoint::new(dst_dir.path())
            .with_symlink_policy(synvero_core::SymlinkPolicy::CopyLink);
        let db = StateDb::open_in_memory().unwrap();

        let res = execute_with_endpoints(&job, &src_ep, &dst_ep, &db, false).unwrap();
        assert_eq!(res.run.status, RunStatus::Succeeded);

        let dst_link = dst_dir.path().join("latest.sh");
        assert!(std::fs::symlink_metadata(&dst_link).unwrap().file_type().is_symlink());
        assert_eq!(
            std::fs::read_link(&dst_link).unwrap().to_string_lossy(),
            "run.sh"
        );

        let dst_script = dst_dir.path().join("run.sh");
        let mode = std::fs::metadata(&dst_script).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[test]
    fn p0_01_rename_detection_verifies_blake3_even_in_size_and_time_mode() {
        let src = MockEndpoint::new();
        let dst = MockEndpoint::new();
        src.insert_file("neu.txt", b"BBB".to_vec(), 50_000);
        dst.insert_file("alt.txt", b"AAA".to_vec(), 50_000);

        src.insert_file("renamed.txt", b"SAME-PAYLOAD".to_vec(), 60_000);
        dst.insert_file("old.txt", b"SAME-PAYLOAD".to_vec(), 60_000);

        let mut job = test_job(SyncMode::Mirror, false);
        job.compare_method = CompareMethod::SizeAndTime;
        job.detect_renames = true;
        job.deletion_guard.enabled = false;

        let db = StateDb::open_in_memory().unwrap();
        let plan = plan_with_endpoints(&job, &src, &dst, &db).unwrap();

        assert!(plan
            .items
            .iter()
            .any(|i| i.relative_path == "renamed.txt" && i.action == ActionKind::RenameOnTarget));
        assert!(plan
            .items
            .iter()
            .any(|i| i.relative_path == "neu.txt" && i.action == ActionKind::CopyToTarget));

        execute_with_endpoints(&job, &src, &dst, &db, false).unwrap();
        assert_eq!(dst.get_file("neu.txt").unwrap(), b"BBB");
        assert!(dst.get_file("alt.txt").is_none());
        assert_eq!(dst.get_file("renamed.txt").unwrap(), b"SAME-PAYLOAD");
        assert!(dst.get_file("old.txt").is_none());
    }

    struct PermanentOnlyEndpoint(MockEndpoint);

    impl Endpoint for PermanentOnlyEndpoint {
        fn capabilities(&self) -> synvero_storage::EndpointCapabilities {
            synvero_storage::EndpointCapabilities {
                supports_recycle_bin: false,
                supports_versioning: false,
                supports_rename: true,
                ..Default::default()
            }
        }
        fn probe(&self, expected_marker_id: Option<&str>, require_marker: bool) -> ProbeStatus {
            self.0.probe(expected_marker_id, require_marker)
        }
        fn init_marker(&self, marker_id: &str) -> Result<synvero_storage::TargetMarker, StorageError> {
            self.0.init_marker(marker_id)
        }
        fn scan(
            &self,
            filter: &PathFilter,
            compute_hash: bool,
        ) -> Result<BTreeMap<String, FileEntry>, StorageError> {
            self.0.scan(filter, compute_hash)
        }
        fn open_read(
            &self,
            relative_path: &str,
        ) -> Result<(Box<dyn Read + Send>, i64), StorageError> {
            self.0.open_read(relative_path)
        }
        fn write_atomic(
            &self,
            relative_path: &str,
            reader: &mut dyn Read,
            modified_ms: i64,
        ) -> Result<u64, StorageError> {
            self.0.write_atomic(relative_path, reader, modified_ms)
        }
        fn write_atomic_expected_size(
            &self,
            relative_path: &str,
            reader: &mut dyn Read,
            modified_ms: i64,
            expected_size: Option<u64>,
        ) -> Result<u64, StorageError> {
            self.0
                .write_atomic_expected_size(relative_path, reader, modified_ms, expected_size)
        }
        fn write_staged_verified(
            &self,
            relative_path: &str,
            reader: &mut dyn Read,
            modified_ms: i64,
            expected_size: Option<u64>,
            expected_hash: Option<&str>,
            allow_overwrite: bool,
        ) -> Result<(u64, String), StorageError> {
            self.0.write_staged_verified(
                relative_path,
                reader,
                modified_ms,
                expected_size,
                expected_hash,
                allow_overwrite,
            )
        }
        fn write_new_exclusive(
            &self,
            relative_path: &str,
            reader: &mut dyn Read,
            modified_ms: i64,
            expected_size: Option<u64>,
        ) -> Result<u64, StorageError> {
            self.0
                .write_new_exclusive(relative_path, reader, modified_ms, expected_size)
        }
        fn archive_before_overwrite(
            &self,
            _relative_path: &str,
            policy: &DeletionPolicy,
        ) -> Result<(), StorageError> {
            if matches!(policy, DeletionPolicy::Permanent) {
                Ok(())
            } else {
                Err(StorageError::Unsupported("not supported".into()))
            }
        }
        fn archive_without_pruning(
            &self,
            _relative_path: &str,
            policy: &DeletionPolicy,
        ) -> Result<Option<String>, StorageError> {
            if matches!(policy, DeletionPolicy::Permanent) {
                Ok(None)
            } else {
                Err(StorageError::Unsupported("not supported".into()))
            }
        }
        fn prune_archived_versions(
            &self,
            _relative_path: &str,
            _policy: &DeletionPolicy,
        ) -> Result<(), StorageError> {
            Ok(())
        }
        fn delete_file(&self, relative_path: &str) -> Result<(), StorageError> {
            self.0.delete_file(relative_path)
        }
        fn rename_file(&self, from: &str, to: &str) -> Result<(), StorageError> {
            self.0.rename_file(from, to)
        }
        fn rename_file_exclusive(&self, from: &str, to: &str) -> Result<(), StorageError> {
            self.0.rename_file_exclusive(from, to)
        }
        fn delete_with_policy(
            &self,
            relative_path: &str,
            policy: &DeletionPolicy,
        ) -> Result<(), StorageError> {
            if matches!(policy, DeletionPolicy::Permanent) {
                self.0.delete_with_policy(relative_path, policy)
            } else {
                Err(StorageError::Unsupported("not supported".into()))
            }
        }
    }

    #[test]
    fn p0_02_aborts_before_touching_files_when_endpoint_lacks_versioning_support() {
        let src = MockEndpoint::new();
        let dst = PermanentOnlyEndpoint(MockEndpoint::new());
        src.insert_file("doc.txt", b"new-version".to_vec(), 20_000);
        dst.0.insert_file("doc.txt", b"old-version".to_vec(), 10_000);

        let mut job = test_job(SyncMode::Update, false);
        job.deletion_policy = DeletionPolicy::Versioning {
            folder_name: ".synvero-versions".into(),
            max_versions: 5,
            max_age_days: 0,
        };

        let db = StateDb::open_in_memory().unwrap();
        let err = execute_with_endpoints(&job, &src, &dst, &db, false).unwrap_err();
        assert!(matches!(err, EngineError::Storage(StorageError::Unsupported(_))));
        assert_eq!(dst.0.get_file("doc.txt").unwrap(), b"old-version");
    }

    #[test]
    fn p0_04_executor_persists_blake3_hash_in_baseline_for_content_hash_protection() {
        let src = MockEndpoint::new();
        let dst = MockEndpoint::new();
        src.insert_file("data.bin", b"AAAA".to_vec(), 50_000);

        let mut job = test_job(SyncMode::TwoWay, false);
        job.compare_method = CompareMethod::ContentHash;
        let db = StateDb::open_in_memory().unwrap();

        execute_with_endpoints(&job, &src, &dst, &db, false).unwrap();
        let baseline = db.load_baseline(&job.id).unwrap();
        let entry = baseline.get("data.bin").unwrap();
        assert!(entry.hash.is_some(), "baseline must persist BLAKE3 hash");

        src.insert_file("data.bin", b"BBBB".to_vec(), 50_000);
        dst.delete_with_policy("data.bin", &DeletionPolicy::Permanent)
            .unwrap();

        let plan = plan_with_endpoints(&job, &src, &dst, &db).unwrap();
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].action, ActionKind::Conflict);
    }

    #[test]
    fn p0_05_single_file_mirror_into_directory_preserves_unrelated_files() {
        let root = tempfile::tempdir().unwrap();
        let src_file = root.path().join("only.txt");
        let dst_dir = root.path().join("target_dir");
        std::fs::write(&src_file, b"important").unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();
        std::fs::write(dst_dir.join("keep_me.txt"), b"must survive").unwrap();

        let src_ep = synvero_storage::LocalEndpoint::new(&src_file);
        let dst_ep = synvero_storage::LocalEndpoint::new(&dst_dir);
        let mut job = test_job(SyncMode::Mirror, false);
        job.deletion_guard.enabled = false;
        let db = StateDb::open_in_memory().unwrap();

        let res = execute_with_endpoints(&job, &src_ep, &dst_ep, &db, false).unwrap();
        assert_eq!(res.run.files_copied, 1);
        assert_eq!(res.run.files_deleted, 0);
        assert_eq!(std::fs::read(dst_dir.join("only.txt")).unwrap(), b"important");
        assert_eq!(
            std::fs::read(dst_dir.join("keep_me.txt")).unwrap(),
            b"must survive"
        );

        let err = plan_with_endpoints(&job, &dst_ep, &src_ep, &db).unwrap_err();
        assert!(matches!(err, EngineError::InvalidEndpointConfiguration(_)));
    }

    #[test]
    fn p0_06_rejects_execution_when_plan_changes_after_preview() {
        let src = MockEndpoint::new();
        let dst = MockEndpoint::new();
        src.insert_file("a.txt", b"v1".to_vec(), 10_000);

        let job = test_job(SyncMode::Mirror, false);
        let db = StateDb::open_in_memory().unwrap();
        let preview = plan_with_endpoints(&job, &src, &dst, &db).unwrap();

        src.insert_file("b.txt", b"new-surprise".to_vec(), 11_000);

        let err = execute_with_endpoints_verified(
            &job,
            &src,
            &dst,
            &db,
            false,
            &[],
            Some(&preview.fingerprint),
            None,
            None,
        )
        .unwrap_err();
        assert!(matches!(err, EngineError::PlanChanged(_)));
        assert!(dst.get_file("a.txt").is_none());
        assert!(dst.get_file("b.txt").is_none());
    }

    #[test]
    fn p1_05_upkeeps_baseline_for_equal_trees_and_prunes_both_deleted() {
        let src = MockEndpoint::new();
        let dst = MockEndpoint::new();
        src.insert_file("same.txt", b"identical".to_vec(), 20_000);
        dst.insert_file("same.txt", b"identical".to_vec(), 20_000);

        let db = StateDb::open_in_memory().unwrap();
        let job = test_job(SyncMode::TwoWay, false);

        // First Two-Way run on already-equal trees must still populate baseline!
        let r1 = execute_with_endpoints(&job, &src, &dst, &db, false).unwrap();
        assert_eq!(r1.run.status, RunStatus::Succeeded);
        let bl1 = db.load_baseline(&job.id).unwrap();
        assert!(bl1.contains_key("same.txt"), "equal file must be recorded in baseline");

        // Now delete on both sides and run again -> stale baseline entry must be pruned.
        src.delete_file("same.txt").unwrap();
        dst.delete_file("same.txt").unwrap();
        let r2 = execute_with_endpoints(&job, &src, &dst, &db, false).unwrap();
        assert_eq!(r2.run.status, RunStatus::Succeeded);
        let bl2 = db.load_baseline(&job.id).unwrap();
        assert!(!bl2.contains_key("same.txt"), "both-deleted baseline entry must be pruned");
    }

    #[test]
    fn p1_18_cancelled_run_reports_explicit_cancelled_status() {
        let src = MockEndpoint::new();
        let dst = MockEndpoint::new();
        src.insert_file("a.txt", b"hello".to_vec(), 10_000);

        let db = StateDb::open_in_memory().unwrap();
        let job = test_job(SyncMode::Update, false);
        let cancel = Arc::new(AtomicBool::new(true));

        let res = execute_with_endpoints_verified(
            &job,
            &src,
            &dst,
            &db,
            false,
            &[],
            None,
            Some(cancel),
            None,
        )
        .unwrap();
        assert_eq!(res.run.status, RunStatus::Cancelled);
        assert!(dst.get_file("a.txt").is_none());
        assert_eq!(
            db.last_run_for_job(&job.id).unwrap().unwrap().status,
            RunStatus::Cancelled
        );
    }
}
