use std::collections::VecDeque;
use std::io::ErrorKind;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use synvero_core::{
    build_plan, ActionKind, BaselineEntry, CompareMethod, ConflictKind, ConflictRecord,
    DeletionPolicy, ExecutionResult, FilterError, JobConfig, PathFilter, PlanItem, ProbeStatus,
    RunErrorItem, RunRecord, RunStatus, SafetyCheck, SyncPlan, SyncProgressEvent, TransferConfig,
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

pub fn plan_with_endpoints(
    job: &JobConfig,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
) -> Result<SyncPlan, EngineError> {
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

    let versions_dir = match &job.deletion_policy {
        DeletionPolicy::Versioning { folder_name, .. }
        | DeletionPolicy::StaggeredVersioning { folder_name, .. } => Some(folder_name.clone()),
        _ => None,
    };

    // Load optional `.synveroignore` from the source root if present.
    let mut ignore_lines = Vec::new();
    if let Ok((mut reader, _)) = source_ep.open_read(".synveroignore") {
        let mut raw = String::new();
        if std::io::Read::read_to_string(&mut reader, &mut raw).is_ok() {
            ignore_lines.extend(raw.lines().map(str::to_string));
        }
    }

    let filter = PathFilter::from_config_with_ignore_lines(&job.filters, &ignore_lines)?
        .with_ignored_root_dir(versions_dir);
    let compute_hash = job.compare_method == CompareMethod::ContentHash;

    let source_entries = source_ep.scan(&filter, compute_hash)?;
    let target_entries = target_ep.scan(&filter, compute_hash)?;
    let baseline = db.load_baseline(&job.id)?;

    Ok(build_plan(job, &source_entries, &target_entries, &baseline))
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
    execute_with_endpoints_filtered(
        job,
        source_ep,
        target_ep,
        db,
        allow_guarded_deletions,
        &[],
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
    execute_with_endpoints_filtered(
        job,
        source_ep,
        target_ep,
        db,
        allow_guarded_deletions,
        &[],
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
    let started_at_ms = Utc::now().timestamp_millis();
    let started_instant = Instant::now();
    let run_id = Uuid::new_v4().to_string();

    let mut plan = match plan_with_endpoints(job, source_ep, target_ep, db) {
        Ok(p) => p,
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
            let _ = db.record_run(&record);
            return Err(err);
        }
        Err(err) => return Err(err),
    };

    if !skip_paths.is_empty() {
        let skipped: std::collections::HashSet<&str> =
            skip_paths.iter().map(String::as_str).collect();
        plan.items
            .retain(|item| !skipped.contains(item.relative_path.as_str()));
        plan.summary.total_actions = plan.items.len() as u32;
        plan.summary.bytes_to_transfer = plan
            .items
            .iter()
            .filter_map(|item| item.source_size.or(item.target_size))
            .sum();
    }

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
        let _ = db.record_run(&record);
        return Err(EngineError::BlockedBySafety(plan.safety));
    }

    if job.min_free_space_mb > 0 && plan.summary.bytes_to_transfer > 0 {
        if let Some(avail) = target_ep.available_space_bytes() {
            let min_bytes = job.min_free_space_mb.saturating_mul(1024 * 1024);
            let required = plan.summary.bytes_to_transfer.saturating_add(min_bytes);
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
                let _ = db.record_run(&record);
                return Err(err);
            }
        }
    }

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
                    job,
                    item,
                    source_ep,
                    target_ep,
                    db,
                    limiter_clone.as_ref(),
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

    let finished = counters.into_inner().unwrap();
    let status = if was_cancelled {
        RunStatus::PartialFailure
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
    db.record_run(&run)?;

    Ok(ExecutionResult {
        run,
        errors: finished.errors,
    })
}

fn execute_single_item(
    job: &JobConfig,
    item: &PlanItem,
    source_ep: &dyn Endpoint,
    target_ep: &dyn Endpoint,
    db: &StateDb,
    limiter: Option<&Arc<BandwidthLimiter>>,
    counters: &Mutex<ExecutionCounters>,
) {
    let now_ms = Utc::now().timestamp_millis();
    match item.action {
        ActionKind::CopyToTarget | ActionKind::UpdateTarget => {
            let is_update = item.action == ActionKind::UpdateTarget;
            let op = || -> Result<(u64, u64, i64), StorageError> {
                if is_update {
                    target_ep.archive_before_overwrite(&item.relative_path, &job.deletion_policy)?;
                }
                transfer_file_with_options(
                    source_ep,
                    target_ep,
                    &item.relative_path,
                    is_update,
                    job,
                    limiter.cloned(),
                )
            };
            match run_with_retry(&job.transfer, op) {
                Ok((bytes_written, file_size, modified_ms)) => {
                    let _ = db.upsert_baseline_entry(
                        &job.id,
                        &BaselineEntry {
                            relative_path: item.relative_path.clone(),
                            size: file_size,
                            modified_ms,
                            hash: None,
                            synced_at_ms: now_ms,
                        },
                    );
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
            let op = || target_ep.delete_with_policy(&item.relative_path, &job.deletion_policy);
            match run_with_retry(&job.transfer, op) {
                Ok(()) => {
                    let _ = db.delete_baseline_entry(&job.id, &item.relative_path);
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
            let op = || -> Result<(u64, u64, i64), StorageError> {
                if is_update {
                    source_ep.archive_before_overwrite(&item.relative_path, &job.deletion_policy)?;
                }
                transfer_file_with_options(
                    target_ep,
                    source_ep,
                    &item.relative_path,
                    is_update,
                    job,
                    limiter.cloned(),
                )
            };
            match run_with_retry(&job.transfer, op) {
                Ok((bytes_written, file_size, modified_ms)) => {
                    let _ = db.upsert_baseline_entry(
                        &job.id,
                        &BaselineEntry {
                            relative_path: item.relative_path.clone(),
                            size: file_size,
                            modified_ms,
                            hash: None,
                            synced_at_ms: now_ms,
                        },
                    );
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
                let op = || target_ep.rename_file(from, &item.relative_path);
                match run_with_retry(&job.transfer, op) {
                    Ok(()) => {
                        let _ = db.delete_baseline_entry(&job.id, from);
                        let _ = db.upsert_baseline_entry(
                            &job.id,
                            &BaselineEntry {
                                relative_path: item.relative_path.clone(),
                                size: item.source_size.unwrap_or(0),
                                modified_ms: item.source_modified_ms.unwrap_or(now_ms),
                                hash: None,
                                synced_at_ms: now_ms,
                            },
                        );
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
            let op = || source_ep.delete_with_policy(&item.relative_path, &job.deletion_policy);
            match run_with_retry(&job.transfer, op) {
                Ok(()) => {
                    let _ = db.delete_baseline_entry(&job.id, &item.relative_path);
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
            let op = || -> Result<(u64, i64, String, u64, i64), StorageError> {
                let copy_path = conflict_copy_path(&item.relative_path);
                let (t_bytes, t_mtime) =
                    copy_between_to_path(target_ep, source_ep, &item.relative_path, &copy_path, limiter.cloned())?;
                let _ = copy_between_to_path(
                    target_ep,
                    target_ep,
                    &item.relative_path,
                    &copy_path,
                    limiter.cloned(),
                )?;
                let (s_bytes, s_mtime) =
                    copy_between(source_ep, target_ep, &item.relative_path, limiter.cloned())?;
                Ok((s_bytes, s_mtime, copy_path, t_bytes, t_mtime))
            };
            match run_with_retry(&job.transfer, op) {
                Ok((s_bytes, s_mtime, copy_path, t_bytes, t_mtime)) => {
                    let _ = db.upsert_baseline_entry(
                        &job.id,
                        &BaselineEntry {
                            relative_path: item.relative_path.clone(),
                            size: s_bytes,
                            modified_ms: s_mtime,
                            hash: None,
                            synced_at_ms: now_ms,
                        },
                    );
                    let _ = db.upsert_baseline_entry(
                        &job.id,
                        &BaselineEntry {
                            relative_path: copy_path,
                            size: t_bytes,
                            modified_ms: t_mtime,
                            hash: None,
                            synced_at_ms: now_ms,
                        },
                    );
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
                detected_at_ms: now_ms,
            };
            let _ = db.upsert_conflict(&record);
        }
    }
}

pub fn conflict_copy_path(relative_path: &str) -> String {
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let (dir, name) = match relative_path.rsplit_once('/') {
        Some((d, f)) => (Some(d), f),
        None => (None, relative_path),
    };
    let copy_name = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => {
            format!("{stem}.conflict-{stamp}.{ext}")
        }
        _ => format!("{name}.conflict-{stamp}"),
    };
    match dir {
        Some(d) => format!("{d}/{copy_name}"),
        None => copy_name,
    }
}

pub(crate) fn copy_between_to_path(
    from: &dyn Endpoint,
    to: &dyn Endpoint,
    src_relative_path: &str,
    dst_relative_path: &str,
    limiter: Option<Arc<BandwidthLimiter>>,
) -> Result<(u64, i64), StorageError> {
    let (reader, modified_ms) = from.open_read(src_relative_path)?;
    let mut throttled = ThrottledReader::new(reader, limiter);
    let bytes = to.write_atomic(dst_relative_path, &mut throttled, modified_ms)?;
    Ok((bytes, modified_ms))
}

pub(crate) fn copy_between(
    from: &dyn Endpoint,
    to: &dyn Endpoint,
    relative_path: &str,
    limiter: Option<Arc<BandwidthLimiter>>,
) -> Result<(u64, i64), StorageError> {
    copy_between_to_path(from, to, relative_path, relative_path, limiter)
}

/// Transfers a single file with support for:
/// 1. `SymlinkPolicy::CopyLink`: recreates symbolic links directly instead of copying target bytes.
/// 2. Block-level BLAKE3 delta sync for existing local/SMB files >= 4 MiB when unthrottled.
/// 3. `preserve_permissions`: propagates POSIX mode bits (Unix) or read-only flags (Windows).
///
/// Returns `(bytes_written_on_wire, final_file_size, modified_ms)`.
fn transfer_file_with_options(
    from: &dyn Endpoint,
    to: &dyn Endpoint,
    relative_path: &str,
    is_update: bool,
    job: &JobConfig,
    limiter: Option<Arc<BandwidthLimiter>>,
) -> Result<(u64, u64, i64), StorageError> {
    if job.symlink_policy == synvero_core::SymlinkPolicy::CopyLink {
        if let Some(link_target) = from.read_symlink(relative_path)? {
            to.write_symlink(relative_path, &link_target)?;
            return Ok((0, 0, Utc::now().timestamp_millis()));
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
                    match crate::delta::sync_file_delta(
                        &src_path,
                        &dst_path,
                        crate::delta::DEFAULT_BLOCK_SIZE,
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
                                if let Ok(Some(mode)) = from.read_permissions(relative_path) {
                                    let _ = to.write_permissions(relative_path, mode);
                                }
                            }
                            let modified_ms = src_meta
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|d| d.as_millis() as i64)
                                .unwrap_or_else(|| Utc::now().timestamp_millis());
                            return Ok((stats.bytes_written, src_meta.len(), modified_ms));
                        }
                        Err(err) => {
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

    let (bytes, modified_ms) = copy_between(from, to, relative_path, limiter)?;
    if job.preserve_permissions {
        if let Ok(Some(mode)) = from.read_permissions(relative_path) {
            let _ = to.write_permissions(relative_path, mode);
        }
    }
    Ok((bytes, bytes, modified_ms))
}

fn is_retryable(err: &StorageError) -> bool {
    match err {
        StorageError::Io { source, .. } => {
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

fn run_with_retry<T, F>(transfer: &TransferConfig, mut op: F) -> Result<T, StorageError>
where
    F: FnMut() -> Result<T, StorageError>,
{
    let mut attempt = 0u32;
    loop {
        match op() {
            Ok(val) => return Ok(val),
            Err(err) if attempt < transfer.max_retries && is_retryable(&err) => {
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
}
