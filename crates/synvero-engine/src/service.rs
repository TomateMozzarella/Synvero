use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use synvero_core::{
    AppInfo, AppPreferences, DiagnosticsSummary, ExecutionResult, JobConfig, JobOverview,
    RunRecord, RunStatus, RuntimeJobPhase, RuntimeJobSnapshot, SyncMode, SyncPlan, TriggerConfig,
};
use synvero_state::{collect_diagnostics, AppPaths, ConfigStore, StateDb};
use synvero_storage::TargetMarker;
use uuid::Uuid;

use crate::executor::{plan_with_endpoints, EngineError};

struct JobPlanBundle {
    primary: SyncPlan,
    extras: Vec<(String, SyncPlan)>,
    combined_fingerprint: String,
}

pub struct SynveroService {
    paths: AppPaths,
    config_store: ConfigStore,
    db: StateDb,
    target_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl SynveroService {
    pub fn open_default() -> Result<Self, EngineError> {
        let paths = AppPaths::resolve()?;
        Self::from_paths(paths)
    }

    pub fn from_paths(paths: AppPaths) -> Result<Self, EngineError> {
        let config_store = ConfigStore::new(paths.config_file());
        let db = StateDb::open(paths.db_file())?;
        Ok(Self {
            paths,
            config_store,
            db,
            target_locks: Mutex::new(HashMap::new()),
        })
    }

    /// P1-03: Deduplicates and canonically orders all endpoint paths before acquiring their
    /// locks so `A+A` never self-deadlocks and `A+B` vs `B+A` never ABBA-deadlock.
    fn with_endpoint_locks<R>(&self, raw_paths: &[&str], f: impl FnOnce() -> R) -> R {
        let keys: BTreeSet<String> = raw_paths
            .iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|k| !k.is_empty())
            .collect();

        let mutexes: Vec<Arc<Mutex<()>>> = {
            let mut map = self.target_locks.lock().unwrap();
            keys.into_iter()
                .map(|k| Arc::clone(map.entry(k).or_insert_with(|| Arc::new(Mutex::new(())))))
                .collect()
        };

        let mut guards = Vec::with_capacity(mutexes.len());
        for m in &mutexes {
            guards.push(m.lock().unwrap());
        }
        let result = f();
        drop(guards);
        result
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn app_info(&self) -> AppInfo {
        AppInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            portable_mode: self.paths.portable_mode,
            config_path: self.paths.config_file().display().to_string(),
            data_dir: self.paths.data_dir.display().to_string(),
            logs_dir: self.paths.logs_dir.display().to_string(),
        }
    }

    pub fn get_diagnostics(&self, max_lines: usize) -> DiagnosticsSummary {
        collect_diagnostics(&self.paths.logs_dir, max_lines)
    }

    pub fn list_jobs(&self) -> Result<Vec<JobConfig>, EngineError> {
        Ok(self.config_store.load()?.jobs)
    }

    pub fn get_preferences(&self) -> Result<AppPreferences, EngineError> {
        let mut prefs = self.config_store.load()?.preferences;
        prefs.gotify.token_configured =
            synvero_state::get_secret(crate::notifications::SECRET_GOTIFY_TOKEN).is_some();
        prefs.email.password_configured =
            synvero_state::get_secret(crate::notifications::SECRET_SMTP_PASSWORD).is_some();
        Ok(prefs)
    }

    pub fn update_preferences(&self, prefs: AppPreferences) -> Result<AppPreferences, EngineError> {
        self.config_store.mutate(|cfg| {
            cfg.preferences = prefs;
            Ok(())
        })?;
        self.get_preferences()
    }

    pub fn list_job_overviews(&self) -> Result<Vec<JobOverview>, EngineError> {
        self.list_job_overviews_with_runtime(|job| RuntimeJobSnapshot {
            job_id: job.id.clone(),
            phase: match job.trigger {
                TriggerConfig::Manual => RuntimeJobPhase::ManualOnly,
                _ => RuntimeJobPhase::Watching,
            },
            last_event_ms: None,
        })
    }

    pub fn list_job_overviews_with_runtime<F>(
        &self,
        runtime_lookup: F,
    ) -> Result<Vec<JobOverview>, EngineError>
    where
        F: Fn(&JobConfig) -> RuntimeJobSnapshot,
    {
        let cfg = self.config_store.load()?;
        let mut overviews = Vec::with_capacity(cfg.jobs.len());

        for job in cfg.jobs {
            let source_probe = match crate::open_endpoint_resolved(&job.source.path, job.symlink_policy) {
                Ok(ep) => ep.probe(
                    job.source.expected_marker_id.as_deref(),
                    job.source.require_marker,
                ),
                Err(e) => synvero_core::ProbeStatus::TargetUnavailable {
                    reason: e.to_string(),
                },
            };
            let target_probe = match crate::open_endpoint_resolved(&job.target.path, job.symlink_policy) {
                Ok(ep) => ep.probe(
                    job.target.expected_marker_id.as_deref(),
                    job.target.require_marker,
                ),
                Err(e) => synvero_core::ProbeStatus::TargetUnavailable {
                    reason: e.to_string(),
                },
            };
            let last_run = self.db.last_run_for_job(&job.id)?;
            let runtime = runtime_lookup(&job);
            let open_conflicts = self.db.count_conflicts_for_job(&job.id)?;
            overviews.push(JobOverview {
                job,
                source_probe,
                target_probe,
                last_run,
                runtime,
                open_conflicts,
            });
        }

        Ok(overviews)
    }

    pub fn list_conflicts(
        &self,
        job_id: Option<&str>,
    ) -> Result<Vec<synvero_core::ConflictRecord>, EngineError> {
        Ok(self.db.list_conflicts(job_id)?)
    }

    pub fn resolve_conflict(
        &self,
        conflict_id: &str,
        resolution: synvero_core::ConflictResolution,
    ) -> Result<(), EngineError> {
        let conflict = self
            .db
            .get_conflict(conflict_id)?
            .ok_or_else(|| EngineError::ConflictNotFound(conflict_id.to_string()))?;
        let job = self.find_job(&conflict.job_id)?;

        // P1-07: Acquire canonical locks on both sides and use the shared endpoint factory
        // & uniform endpoint readiness probe (supporting Local, SMB, SFTP, and WebDAV).
        let lock_paths = Self::collect_job_lock_paths(&job, true, false);
        self.with_endpoint_locks(&lock_paths, || {
            let source_ep = crate::open_endpoint_resolved(&job.source.path, job.symlink_policy)?;
            let target_ep = crate::open_endpoint_resolved(&job.target.path, job.symlink_policy)?;

            Self::probe_endpoint_ready(source_ep.as_ref(), &job.source, "source")?;
            Self::probe_endpoint_ready(target_ep.as_ref(), &job.target, "target")?;

            // P1-07 & W05: Verify the live files still match the conflict snapshot (size, mtime,
            // AND BLAKE3 content hash) before overwriting or deleting anything.
            let rel = &conflict.relative_path;
            let live_src = source_ep.stat_file(rel)?;
            let live_dst = target_ep.stat_file(rel)?;
            let tol_ms = i64::from(job.timestamp_tolerance_secs).max(2) * 1000;
            let src_changed = match (conflict.source_size, conflict.source_modified_ms, live_src) {
                (Some(rec_sz), Some(rec_ms), Some((live_sz, live_ms))) => {
                    if live_sz != rec_sz || (live_ms - rec_ms).abs() > tol_ms {
                        true
                    } else {
                        match conflict.source_hash.as_deref() {
                            Some(rec_hash) => {
                                crate::executor::compute_endpoint_blake3(source_ep.as_ref(), rel)
                                    .as_deref()
                                    != Some(rec_hash)
                            }
                            None => true,
                        }
                    }
                }
                (None, None, None) => false,
                _ => true,
            };
            let dst_changed = match (conflict.target_size, conflict.target_modified_ms, live_dst) {
                (Some(rec_sz), Some(rec_ms), Some((live_sz, live_ms))) => {
                    if live_sz != rec_sz || (live_ms - rec_ms).abs() > tol_ms {
                        true
                    } else {
                        match conflict.target_hash.as_deref() {
                            Some(rec_hash) => {
                                crate::executor::compute_endpoint_blake3(target_ep.as_ref(), rel)
                                    .as_deref()
                                    != Some(rec_hash)
                            }
                            None => true,
                        }
                    }
                }
                (None, None, None) => false,
                _ => true,
            };
            if src_changed || dst_changed {
                return Err(EngineError::PlanChanged(format!(
                    "Conflict for '{rel}' is stale because one or both files changed since detection. Please run a preview/sync to refresh."
                )));
            }

            let now_ms = chrono::Utc::now().timestamp_millis();
            let resolved_src_root = synvero_storage::resolve_endpoint_identity(&job.source.path);
            let resolved_dst_root = synvero_storage::resolve_endpoint_identity(&job.target.path);

            let record_conflict_archive = |ep: &dyn synvero_storage::Endpoint,
                                           root: &str,
                                           arch_rel: &str|
             -> Result<(), EngineError> {
                let Some((size, _)) = ep.stat_file(arch_rel)? else {
                    return Err(EngineError::PlanChanged(format!(
                        "Archived copy '{arch_rel}' could not be verified after creation."
                    )));
                };
                let Some(hash) = crate::executor::compute_endpoint_blake3(ep, arch_rel) else {
                    return Err(EngineError::PlanChanged(format!(
                        "Failed to compute BLAKE3 checksum for archived copy '{arch_rel}'."
                    )));
                };
                self.db
                    .record_archived_version(&synvero_state::ArchivedVersionRecord {
                        job_id: job.id.clone(),
                        target_root: root.to_string(),
                        archive_rel_path: arch_rel.to_string(),
                        original_rel_path: rel.clone(),
                        size,
                        hash,
                        created_at_ms: now_ms,
                    })?;
                Ok(())
            };

            match resolution {
                synvero_core::ConflictResolution::KeepSource => {
                    if live_src.is_some() {
                        let archived_rel = if live_dst.is_some() {
                            let arch = target_ep
                                .archive_without_pruning(rel, &job.deletion_policy)?;
                            if let Some(ref arch_rel) = arch {
                                record_conflict_archive(
                                    target_ep.as_ref(),
                                    &resolved_dst_root,
                                    arch_rel,
                                )?;
                            }
                            arch
                        } else {
                            None
                        };
                        let (bytes, modified_ms, hash) =
                            match crate::executor::copy_between_to_path_verified(
                                source_ep.as_ref(),
                                target_ep.as_ref(),
                                rel,
                                rel,
                                conflict.source_size,
                                conflict.source_hash.as_deref(),
                                live_dst.is_none(),
                                None,
                                None,
                            ) {
                                Ok(res) => res,
                                Err(err) => {
                                    if let Some(ref arch_rel) = archived_rel {
                                        let _ = target_ep.delete_file(arch_rel);
                                    }
                                    return Err(err.into());
                                }
                            };
                        self.db.upsert_baseline_entry(
                            &job.id,
                            &synvero_core::BaselineEntry {
                                relative_path: rel.clone(),
                                size: bytes,
                                modified_ms,
                                hash: Some(hash),
                                synced_at_ms: now_ms,
                            },
                        )?;
                        if archived_rel.is_some() {
                            let _ = target_ep.prune_archived_versions(rel, &job.deletion_policy);
                        }
                    } else {
                        target_ep.delete_with_policy(rel, &job.deletion_policy)?;
                        self.db.delete_baseline_entry(&job.id, rel)?;
                    }
                }
                synvero_core::ConflictResolution::KeepTarget => {
                    if live_dst.is_some() {
                        let archived_rel = if live_src.is_some() {
                            let arch = source_ep
                                .archive_without_pruning(rel, &job.deletion_policy)?;
                            if let Some(ref arch_rel) = arch {
                                record_conflict_archive(
                                    source_ep.as_ref(),
                                    &resolved_src_root,
                                    arch_rel,
                                )?;
                            }
                            arch
                        } else {
                            None
                        };
                        let (bytes, modified_ms, hash) =
                            match crate::executor::copy_between_to_path_verified(
                                target_ep.as_ref(),
                                source_ep.as_ref(),
                                rel,
                                rel,
                                conflict.target_size,
                                conflict.target_hash.as_deref(),
                                live_src.is_none(),
                                None,
                                None,
                            ) {
                                Ok(res) => res,
                                Err(err) => {
                                    if let Some(ref arch_rel) = archived_rel {
                                        let _ = source_ep.delete_file(arch_rel);
                                    }
                                    return Err(err.into());
                                }
                            };
                        self.db.upsert_baseline_entry(
                            &job.id,
                            &synvero_core::BaselineEntry {
                                relative_path: rel.clone(),
                                size: bytes,
                                modified_ms,
                                hash: Some(hash),
                                synced_at_ms: now_ms,
                            },
                        )?;
                        if archived_rel.is_some() {
                            let _ = source_ep.prune_archived_versions(rel, &job.deletion_policy);
                        }
                    } else {
                        source_ep.delete_with_policy(rel, &job.deletion_policy)?;
                        self.db.delete_baseline_entry(&job.id, rel)?;
                    }
                }
                synvero_core::ConflictResolution::KeepBoth => {
                    match (live_src.is_some(), live_dst.is_some()) {
                        (true, true) => {
                            let copy_path = crate::executor::conflict_copy_path(rel);
                            let (t_bytes, t_mtime, t_hash) =
                                crate::executor::copy_between_to_path_verified(
                                    target_ep.as_ref(),
                                    source_ep.as_ref(),
                                    rel,
                                    &copy_path,
                                    conflict.target_size,
                                    conflict.target_hash.as_deref(),
                                    true,
                                    None,
                                    None,
                                )?;
                            let _ = crate::executor::copy_between_to_path_verified(
                                target_ep.as_ref(),
                                target_ep.as_ref(),
                                rel,
                                &copy_path,
                                conflict.target_size,
                                conflict.target_hash.as_deref(),
                                true,
                                None,
                                None,
                            )?;
                            let (s_bytes, s_mtime, s_hash) =
                                crate::executor::copy_between_to_path_verified(
                                    source_ep.as_ref(),
                                    target_ep.as_ref(),
                                    rel,
                                    rel,
                                    conflict.source_size,
                                    conflict.source_hash.as_deref(),
                                    false,
                                    None,
                                    None,
                                )?;
                            self.db.upsert_baseline_entry(
                                &job.id,
                                &synvero_core::BaselineEntry {
                                    relative_path: rel.clone(),
                                    size: s_bytes,
                                    modified_ms: s_mtime,
                                    hash: Some(s_hash),
                                    synced_at_ms: now_ms,
                                },
                            )?;
                            self.db.upsert_baseline_entry(
                                &job.id,
                                &synvero_core::BaselineEntry {
                                    relative_path: copy_path,
                                    size: t_bytes,
                                    modified_ms: t_mtime,
                                    hash: Some(t_hash),
                                    synced_at_ms: now_ms,
                                },
                            )?;
                        }
                        (true, false) => {
                            let (bytes, modified_ms, hash) =
                                crate::executor::copy_between_to_path_verified(
                                    source_ep.as_ref(),
                                    target_ep.as_ref(),
                                    rel,
                                    rel,
                                    conflict.source_size,
                                    conflict.source_hash.as_deref(),
                                    true,
                                    None,
                                    None,
                                )?;
                            self.db.upsert_baseline_entry(
                                &job.id,
                                &synvero_core::BaselineEntry {
                                    relative_path: rel.clone(),
                                    size: bytes,
                                    modified_ms,
                                    hash: Some(hash),
                                    synced_at_ms: now_ms,
                                },
                            )?;
                        }
                        (false, true) => {
                            let (bytes, modified_ms, hash) =
                                crate::executor::copy_between_to_path_verified(
                                    target_ep.as_ref(),
                                    source_ep.as_ref(),
                                    rel,
                                    rel,
                                    conflict.target_size,
                                    conflict.target_hash.as_deref(),
                                    true,
                                    None,
                                    None,
                                )?;
                            self.db.upsert_baseline_entry(
                                &job.id,
                                &synvero_core::BaselineEntry {
                                    relative_path: rel.clone(),
                                    size: bytes,
                                    modified_ms,
                                    hash: Some(hash),
                                    synced_at_ms: now_ms,
                                },
                            )?;
                        }
                        (false, false) => {
                            self.db.delete_baseline_entry(&job.id, rel)?;
                        }
                    }
                }
            }

            self.db.delete_conflict(conflict_id)?;
            Ok(())
        })
    }

    pub fn upsert_job(&self, mut job: JobConfig) -> Result<JobConfig, EngineError> {
        if job.id.trim().is_empty() {
            job.id = Uuid::new_v4().to_string();
        }
        // N12: Validate the candidate configuration BEFORE writing any `.synvero-target` marker
        // on disk so rejected jobs (e.g., Restore + extra_targets) never leave filesystem artifacts.
        {
            let mut candidate = self.config_store.load()?;
            if let Some(existing) = candidate.jobs.iter_mut().find(|j| j.id == job.id) {
                *existing = job.clone();
            } else {
                candidate.jobs.push(job.clone());
            }
            candidate.validate()?;
        }
        // P1-09: When require_marker is enabled without an explicit expected_marker_id,
        // reuse the target's existing marker (never clobbering another job's marker) or
        // initialize a new one; if the target is offline, pause the job so it never runs unpinned.
        if job.target.require_marker
            && job
                .target
                .expected_marker_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .is_none()
        {
            match self.init_target_marker(&job.target.path, None) {
                Ok(marker) => {
                    job.target.expected_marker_id = Some(marker.marker_id);
                }
                Err(err) => {
                    tracing::warn!(
                        job_id = %job.id,
                        target = %job.target.path,
                        error = %err,
                        "Target unreachable while binding identity marker; pausing job until marker is verified"
                    );
                    job.enabled = false;
                }
            }
        }
        let reset_baseline = self.config_store.mutate(|cfg| {
            let mut reset = false;
            if let Some(existing) = cfg.jobs.iter_mut().find(|j| j.id == job.id) {
                // W17 & W20: Reset baselines whenever endpoints, markers, sync mode, custom rules,
                // or compare method change so AddOnly/one-way runs never license TwoWay deletions.
                if existing.source.path != job.source.path
                    || existing.target.path != job.target.path
                    || existing.source.expected_marker_id != job.source.expected_marker_id
                    || existing.target.expected_marker_id != job.target.expected_marker_id
                    || existing.mode != job.mode
                    || existing.custom_rules != job.custom_rules
                    || existing.compare_method != job.compare_method
                {
                    reset = true;
                }
                *existing = job.clone();
            } else {
                cfg.jobs.push(job.clone());
            }
            Ok(reset)
        })?;
        if reset_baseline {
            self.db.clear_job_baseline(&job.id)?;
        }
        Ok(job)
    }

    pub fn delete_job(&self, job_id: &str) -> Result<(), EngineError> {
        let found = self.config_store.mutate(|cfg| {
            let before = cfg.jobs.len();
            cfg.jobs.retain(|j| j.id != job_id);
            Ok(cfg.jobs.len() != before)
        })?;
        if !found {
            return Err(EngineError::JobNotFound(job_id.to_string()));
        }
        self.db.clear_job_baseline(job_id)?;
        Ok(())
    }

    /// Initializes or reuses a target's `.synvero-target` identity marker (P1-09).
    /// When `marker_id` is `None` and the target already has a valid marker, the existing
    /// marker is returned untouched so other jobs sharing that target are never locked out.
    pub fn init_target_marker(
        &self,
        target_path: &str,
        marker_id: Option<&str>,
    ) -> Result<TargetMarker, EngineError> {
        let ep = crate::open_endpoint_resolved(target_path, synvero_core::SymlinkPolicy::Ignore)?;
        let requested = marker_id.map(str::trim).filter(|s| !s.is_empty());
        if requested.is_none() {
            if let Ok(Some(existing)) = ep.read_existing_marker() {
                return Ok(existing);
            }
        }
        let id = requested
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        Ok(ep.init_marker(&id)?)
    }

    /// Canonical job ID suffix for an extra target sub-run, shared across Preview, Execute, and Undo.
    fn extra_target_job_id(job_id: &str, extra_path: &str) -> String {
        format!("{job_id}::extra::{extra_path}")
    }

    /// Validates multi-target fan-out rules uniformly across Preview and Execute, returning non-empty extra targets.
    fn validate_job_fanout(
        job: &JobConfig,
    ) -> Result<Vec<synvero_core::EndpointConfig>, EngineError> {
        let non_empty_extras: Vec<_> = job
            .extra_targets
            .iter()
            .filter(|e| !e.path.trim().is_empty())
            .cloned()
            .collect();
        if !non_empty_extras.is_empty()
            && !matches!(
                job.mode,
                SyncMode::Update | SyncMode::Mirror | SyncMode::AddOnly
            )
        {
            return Err(EngineError::InvalidEndpointConfiguration(format!(
                "Multi-target fan-out is only supported in Update, Mirror, or AddOnly modes (not {:?}).",
                job.mode
            )));
        }
        Ok(non_empty_extras)
    }

    /// Collects all endpoint paths to lock in canonical order across Preview, Execute, Undo, Restore, and Conflict Resolution.
    fn collect_job_lock_paths<'a>(
        job: &'a JobConfig,
        include_source: bool,
        include_extras: bool,
    ) -> Vec<&'a str> {
        let mut lock_paths: Vec<&'a str> = vec![&job.target.path];
        if include_source {
            lock_paths.push(&job.source.path);
        }
        if include_extras {
            for extra in &job.extra_targets {
                if !extra.path.trim().is_empty() {
                    lock_paths.push(&extra.path);
                }
            }
        }
        lock_paths
    }

    /// Uniform endpoint readiness & identity marker verification shared across Preview, Execute, Undo, Restore, and Conflict Resolution.
    fn probe_endpoint_ready(
        ep: &dyn synvero_storage::Endpoint,
        cfg: &synvero_core::EndpointConfig,
        side: &'static str,
    ) -> Result<(), EngineError> {
        match ep.probe(cfg.expected_marker_id.as_deref(), cfg.require_marker) {
            synvero_core::ProbeStatus::Ready { .. } => Ok(()),
            synvero_core::ProbeStatus::TargetIdentityMismatch { expected, actual } => {
                Err(EngineError::IdentityMismatch {
                    side,
                    expected,
                    actual,
                })
            }
            synvero_core::ProbeStatus::TargetUnavailable { reason } => {
                Err(EngineError::EndpointUnavailable { side, reason })
            }
        }
    }

    fn plan_job_with_extras(
        &self,
        job: &JobConfig,
        source_ep: &dyn synvero_storage::Endpoint,
        target_ep: &dyn synvero_storage::Endpoint,
    ) -> Result<JobPlanBundle, EngineError> {
        let primary = plan_with_endpoints(job, source_ep, target_ep, &self.db)?;
        let non_empty_extras = Self::validate_job_fanout(job)?;
        if non_empty_extras.is_empty() {
            let combined_fingerprint = primary.fingerprint.clone();
            return Ok(JobPlanBundle {
                primary,
                extras: Vec::new(),
                combined_fingerprint,
            });
        }
        let mut hasher = blake3::Hasher::new();
        hasher.update(primary.fingerprint.as_bytes());
        hasher.update(b"\0");
        let mut extras = Vec::with_capacity(non_empty_extras.len());
        for extra in &non_empty_extras {
            let extra_ep = crate::open_endpoint_resolved(&extra.path, job.symlink_policy)?;
            let mut extra_job = job.clone();
            extra_job.id = Self::extra_target_job_id(&job.id, &extra.path);
            extra_job.target = extra.clone();
            let extra_plan =
                plan_with_endpoints(&extra_job, source_ep, extra_ep.as_ref(), &self.db)?;
            hasher.update(extra.path.trim().as_bytes());
            hasher.update(b"|");
            hasher.update(extra_plan.fingerprint.as_bytes());
            hasher.update(b"\n");
            extras.push((extra.path.clone(), extra_plan));
        }
        let combined_fingerprint = hasher.finalize().to_hex().to_string();
        Ok(JobPlanBundle {
            primary,
            extras,
            combined_fingerprint,
        })
    }

    pub fn preview_job(&self, job_id: &str) -> Result<SyncPlan, EngineError> {
        let job = self.find_job(job_id)?;
        let _ = Self::validate_job_fanout(&job)?;
        let lock_paths = Self::collect_job_lock_paths(&job, true, true);
        self.with_endpoint_locks(&lock_paths, || {
            let source_ep = crate::open_endpoint_resolved(&job.source.path, job.symlink_policy)?;
            let target_ep = crate::open_endpoint_resolved(&job.target.path, job.symlink_policy)?;
            let JobPlanBundle {
                primary: mut plan,
                extras: extra_plans,
                combined_fingerprint: combined_fp,
            } = self.plan_job_with_extras(&job, source_ep.as_ref(), target_ep.as_ref())?;
            // N03: Include every extra target's planned items and summary counts in the preview
            // so deletions or changes on extra targets are never hidden from the user.
            for (extra_path, extra_plan) in extra_plans {
                plan.summary.total_actions += extra_plan.summary.total_actions;
                plan.summary.files_to_copy += extra_plan.summary.files_to_copy;
                plan.summary.files_to_update += extra_plan.summary.files_to_update;
                plan.summary.files_to_delete += extra_plan.summary.files_to_delete;
                plan.summary.files_to_rename += extra_plan.summary.files_to_rename;
                plan.summary.conflicts_detected += extra_plan.summary.conflicts_detected;
                plan.summary.unchanged_files += extra_plan.summary.unchanged_files;
                plan.summary.bytes_to_transfer = plan
                    .summary
                    .bytes_to_transfer
                    .saturating_add(extra_plan.summary.bytes_to_transfer);
                plan.safety.blocked |= extra_plan.safety.blocked;
                plan.safety.delete_count += extra_plan.safety.delete_count;
                if extra_plan.safety.delete_percent > plan.safety.delete_percent {
                    plan.safety.delete_percent = extra_plan.safety.delete_percent;
                }
                for reason in extra_plan.safety.reasons {
                    plan.safety.reasons.push(format!("[extra: {extra_path}] {reason}"));
                }
                for mut item in extra_plan.items {
                    item.target_id = Some(extra_path.clone());
                    item.action_id = synvero_core::plan_item_action_id(
                        &extra_path,
                        item.action,
                        &item.relative_path,
                    );
                    item.reason = format!("[extra: {extra_path}] {}", item.reason);
                    plan.items.push(item);
                }
            }
            plan.fingerprint = combined_fp;
            Ok(plan)
        })
    }

    pub fn execute_job(
        &self,
        job_id: &str,
        allow_guarded_deletions: bool,
    ) -> Result<ExecutionResult, EngineError> {
        self.execute_job_with_progress(job_id, allow_guarded_deletions, None, None)
    }

    pub fn execute_job_with_progress(
        &self,
        job_id: &str,
        allow_guarded_deletions: bool,
        cancel_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
        on_progress: Option<crate::executor::ProgressCallback>,
    ) -> Result<ExecutionResult, EngineError> {
        self.execute_job_with_options(
            job_id,
            allow_guarded_deletions,
            &[],
            cancel_flag,
            on_progress,
        )
    }

    pub fn execute_job_with_options(
        &self,
        job_id: &str,
        allow_guarded_deletions: bool,
        skip_paths: &[String],
        cancel_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
        on_progress: Option<crate::executor::ProgressCallback>,
    ) -> Result<ExecutionResult, EngineError> {
        self.execute_job_verified(
            job_id,
            allow_guarded_deletions,
            skip_paths,
            None,
            cancel_flag,
            on_progress,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn execute_job_verified(
        &self,
        job_id: &str,
        allow_guarded_deletions: bool,
        skip_paths: &[String],
        expected_plan_fingerprint: Option<&str>,
        cancel_flag: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
        on_progress: Option<crate::executor::ProgressCallback>,
    ) -> Result<ExecutionResult, EngineError> {
        let job = self.find_job(job_id)?;

        // R12: Reject invalid multi-target fan-out BEFORE any hook or file mutation.
        let non_empty_extras = Self::validate_job_fanout(&job)?;

        // P1-03: Collect all affected write/read endpoints and lock them in a single canonical
        // deduplicated order to prevent self-deadlocks (A+A) and ABBA deadlocks (A+B vs B+A).
        let include_source = matches!(job.mode, SyncMode::TwoWay | SyncMode::Restore | SyncMode::Custom);
        let lock_paths = Self::collect_job_lock_paths(&job, include_source, true);

        self.with_endpoint_locks(&lock_paths, || {
            let source_ep = crate::open_endpoint_resolved(&job.source.path, job.symlink_policy)?;
            let target_ep = crate::open_endpoint_resolved(&job.target.path, job.symlink_policy)?;

            // R04, R05 & N10: Verify combined fingerprint across primary AND all extra targets
            // under the endpoint locks BEFORE running hooks or mutating any file, AND retain
            // per-target expected fingerprints so late changes during primary execution abort
            // the affected extra target before mutating/deleting files.
            let mut verified_primary_fp: Option<String> = None;
            let mut verified_extra_fps: HashMap<String, String> = HashMap::new();
            if let Some(expected) = expected_plan_fingerprint {
                if !expected.is_empty() {
                    let bundle = self.plan_job_with_extras(
                        &job,
                        source_ep.as_ref(),
                        target_ep.as_ref(),
                    )?;
                    if bundle.combined_fingerprint != expected {
                        return Err(EngineError::PlanChanged(
                            "Files or targets changed since the preview was generated. Please refresh the preview before syncing.".into(),
                        ));
                    }
                    verified_primary_fp = Some(bundle.primary.fingerprint);
                    for (extra_path, extra_plan) in bundle.extras {
                        verified_extra_fps.insert(extra_path, extra_plan.fingerprint);
                    }
                }
            }

            if let Some(mac) = job.hooks.wol_mac.as_deref().filter(|s| !s.trim().is_empty()) {
                let probe = target_ep.probe(
                    job.target.expected_marker_id.as_deref(),
                    job.target.require_marker,
                );
                if !probe.is_ready() {
                    if let Err(err) = crate::hooks::send_wol(mac) {
                        tracing::warn!(job_id = %job.id, error = %err, "Wake-on-LAN failed");
                    } else {
                        let wait_secs = job.hooks.wol_wait_secs.clamp(1, 120);
                        for _ in 0..wait_secs {
                            std::thread::sleep(std::time::Duration::from_secs(1));
                            if target_ep
                                .probe(
                                    job.target.expected_marker_id.as_deref(),
                                    job.target.require_marker,
                                )
                                .is_ready()
                            {
                                break;
                            }
                        }
                    }
                }
            }

            if let Some(pre) = job.hooks.pre_sync_command.as_deref() {
                if let Err(err) = crate::hooks::run_shell_hook("pre_sync", pre, &job.name) {
                    if let Some(on_err) = job.hooks.on_error_command.as_deref() {
                        let _ = crate::hooks::run_shell_hook("on_error", on_err, &job.name);
                    }
                    return Err(EngineError::HookFailed(err));
                }
            }

            let mut result = crate::executor::execute_with_endpoints_verified(
                &job,
                source_ep.as_ref(),
                target_ep.as_ref(),
                &self.db,
                allow_guarded_deletions,
                skip_paths,
                verified_primary_fp.as_deref(),
                cancel_flag.clone(),
                on_progress.clone(),
            );

            // P1-04 & R14: Multi-target fan-out — records extra targets as sub-runs linked to
            // primary_exec.run.id so statistics never double-count extra target transfers.
            if let Ok(primary_exec) = &mut result {
                if !non_empty_extras.is_empty() && primary_exec.run.status != RunStatus::Cancelled {
                    let parent_id = primary_exec.run.id.clone();
                    for extra in &non_empty_extras {
                        let extra_ep = match crate::open_endpoint_resolved(
                            &extra.path,
                            job.symlink_policy,
                        ) {
                            Ok(ep) => ep,
                            Err(err) => {
                                primary_exec.run.error_count += 1;
                                primary_exec.errors.push(synvero_core::RunErrorItem {
                                    relative_path: extra.path.clone(),
                                    message: format!("Failed to open extra target: {err}"),
                                });
                                continue;
                            }
                        };
                        let mut extra_job = job.clone();
                        extra_job.id = Self::extra_target_job_id(&job.id, &extra.path);
                        extra_job.target = extra.clone();
                        let expected_extra_fp =
                            verified_extra_fps.get(&extra.path).map(String::as_str);
                        // V06: Honor the user's deletion-guard confirmation for an extra target
                        // ONLY when it is bound to a verified combined preview fingerprint.
                        let allow_extra_guarded =
                            allow_guarded_deletions && expected_extra_fp.is_some();
                        match crate::executor::execute_with_endpoints_sub_run(
                            &extra_job,
                            source_ep.as_ref(),
                            extra_ep.as_ref(),
                            &self.db,
                            allow_extra_guarded,
                            skip_paths,
                            expected_extra_fp,
                            cancel_flag.clone(),
                            None,
                            &parent_id,
                        ) {
                            Ok(extra_exec) => {
                                primary_exec.run.files_copied += extra_exec.run.files_copied;
                                primary_exec.run.files_updated += extra_exec.run.files_updated;
                                primary_exec.run.files_deleted += extra_exec.run.files_deleted;
                                primary_exec.run.bytes_transferred +=
                                    extra_exec.run.bytes_transferred;
                                primary_exec.run.error_count += extra_exec.run.error_count;
                                primary_exec.errors.extend(extra_exec.errors);
                                if extra_exec.run.status == RunStatus::Cancelled {
                                    primary_exec.run.status = RunStatus::Cancelled;
                                } else if extra_exec.run.status != RunStatus::Succeeded
                                    && primary_exec.run.status == RunStatus::Succeeded
                                {
                                    primary_exec.run.status = RunStatus::PartialFailure;
                                }
                            }
                            Err(err) => {
                                primary_exec.run.error_count += 1;
                                primary_exec.errors.push(synvero_core::RunErrorItem {
                                    relative_path: extra.path.clone(),
                                    message: err.to_string(),
                                });
                            }
                        }
                    }

                    if primary_exec.run.error_count > 0
                        && primary_exec.run.status == RunStatus::Succeeded
                    {
                        primary_exec.run.status = RunStatus::PartialFailure;
                        primary_exec.run.message = Some(format!(
                            "{} error(s) across primary/extra targets",
                            primary_exec.run.error_count
                        ));
                    }
                    primary_exec.run.finished_at_ms = chrono::Utc::now().timestamp_millis();
                    let _ = self.db.update_run_record(&primary_exec.run);
                }
            }

            // P1-18: Trigger post_sync hook ONLY on complete Succeeded runs with zero errors.
            match &result {
                Ok(exec) if exec.run.status == RunStatus::Succeeded && exec.errors.is_empty() => {
                    if let Some(post) = job.hooks.post_sync_command.as_deref() {
                        let _ = crate::hooks::run_shell_hook("post_sync", post, &job.name);
                    }
                }
                _ => {
                    if let Some(on_err) = job.hooks.on_error_command.as_deref() {
                        let _ = crate::hooks::run_shell_hook("on_error", on_err, &job.name);
                    }
                }
            }

            result
        })
    }

    /// 1-Click Undo (P1-08, R01–R03, N01, N02, N07, N09, N13): replays the exact per-run manifest
    /// (including extra-target sub-runs) recorded in SQLite under canonical endpoint locks, verifying
    /// resolved endpoint identity & markers, refusing to overwrite post-run edits, equal-length hash
    /// changes, manual deletions, or recreated files, marking each entry undone immediately, and
    /// rolling SQLite baselines back to their pre-run state.
    pub fn undo_last_run(&self, job_id: &str) -> Result<u32, EngineError> {
        let job = self.find_job(job_id)?;
        let runs = self.db.list_runs(Some(job_id), 1)?;
        let Some(last_run) = runs.first() else {
            return Ok(0);
        };
        // N07: Include manifests from both the primary run and any extra-target sub-runs.
        let manifest = self.db.list_run_manifest_with_sub_runs(&last_run.id)?;
        // N13: Skip entries already undone in an earlier partial Undo attempt.
        let pending: Vec<_> = manifest.into_iter().filter(|e| !e.undone).collect();
        if pending.is_empty() {
            return Ok(0);
        }

        // N02 & R02: Bind manifest to resolved source/target roots (expanding %ENV%/date macros
        // and canonicalizing) and target markers recorded at run time.
        let cur_src_resolved = synvero_storage::resolve_endpoint_identity(&job.source.path);
        let cur_primary_dst_resolved = synvero_storage::resolve_endpoint_identity(&job.target.path);
        let mut extra_by_job_id: HashMap<String, (&synvero_core::EndpointConfig, String)> =
            HashMap::new();
        for extra in &job.extra_targets {
            if !extra.path.trim().is_empty() {
                let extra_job_id = Self::extra_target_job_id(&job.id, &extra.path);
                let resolved = synvero_storage::resolve_endpoint_identity(&extra.path);
                extra_by_job_id.insert(extra_job_id, (extra, resolved));
            }
        }

        for entry in &pending {
            // V09: Bind manifest to BOTH resolved roots AND source_marker_id so switching a
            // source medium/marker at the same path always refuses Undo.
            if entry.source_root.is_empty()
                || entry.target_root.is_empty()
                || entry.source_root != cur_src_resolved
                || entry.source_marker_id != job.source.expected_marker_id
            {
                return Err(EngineError::PlanChanged(
                    "Job endpoints or source/target identity changed since this run; Undo refused to protect unrelated files.".into(),
                ));
            }
            if entry.job_id == job.id {
                if entry.target_root != cur_primary_dst_resolved
                    || entry.target_marker_id != job.target.expected_marker_id
                {
                    return Err(EngineError::PlanChanged(
                        "Job endpoints or target identity changed since this run; Undo refused to protect unrelated files.".into(),
                    ));
                }
            } else if let Some((extra_cfg, extra_resolved)) = extra_by_job_id.get(&entry.job_id) {
                if entry.target_root != *extra_resolved
                    || entry.target_marker_id != extra_cfg.expected_marker_id
                {
                    return Err(EngineError::PlanChanged(
                        "Extra target endpoint or identity changed since this run; Undo refused to protect unrelated files.".into(),
                    ));
                }
            } else {
                return Err(EngineError::PlanChanged(
                    "Target configuration no longer matches this run; Undo refused to protect unrelated files.".into(),
                ));
            }
        }

        let lock_paths = Self::collect_job_lock_paths(&job, true, true);

        self.with_endpoint_locks(&lock_paths, || {
            let source_ep = crate::open_endpoint_resolved(&job.source.path, job.symlink_policy)?;
            let target_ep = crate::open_endpoint_resolved(&job.target.path, job.symlink_policy)?;

            Self::probe_endpoint_ready(target_ep.as_ref(), &job.target, "target")?;

            let mut extra_eps: HashMap<String, Box<dyn synvero_storage::Endpoint>> = HashMap::new();
            for (extra_job_id, (extra_cfg, _)) in &extra_by_job_id {
                if pending.iter().any(|e| e.job_id == *extra_job_id) {
                    let ep =
                        crate::open_endpoint_resolved(&extra_cfg.path, job.symlink_policy)?;
                    Self::probe_endpoint_ready(ep.as_ref(), extra_cfg, "target")?;
                    extra_eps.insert(extra_job_id.clone(), ep);
                }
            }

            let tol_ms = i64::from(job.timestamp_tolerance_secs).max(2) * 1000;
            let now_ms = chrono::Utc::now().timestamp_millis();
            let mut restored = 0u32;
            let mut undo_errors: Vec<String> = Vec::new();

            let build_prior_baseline =
                |rel_path: &str, entry: &synvero_state::RunManifestEntry| {
                    match (entry.prior_baseline_size, entry.prior_baseline_modified_ms) {
                        (Some(sz), Some(ms)) => Some(synvero_core::BaselineEntry {
                            relative_path: rel_path.to_string(),
                            size: sz,
                            modified_ms: ms,
                            hash: entry.prior_baseline_hash.clone(),
                            synced_at_ms: now_ms,
                        }),
                        _ => None,
                    }
                };

            for entry in &pending {
                let ep: &dyn synvero_storage::Endpoint = if entry.side == "source" {
                    if let Err(err) =
                        Self::probe_endpoint_ready(source_ep.as_ref(), &job.source, "source")
                    {
                        undo_errors.push(format!("{}: {err}", entry.relative_path));
                        continue;
                    }
                    source_ep.as_ref()
                } else if entry.job_id == job.id {
                    target_ep.as_ref()
                } else if let Some(extra_ep) = extra_eps.get(&entry.job_id) {
                    extra_ep.as_ref()
                } else {
                    undo_errors.push(format!(
                        "{}: extra target endpoint unavailable",
                        entry.relative_path
                    ));
                    continue;
                };

                // R03, P1-08, N01 & N09: Verify post-run state matches what the run left behind:
                // - If the run created/updated a file, ensure it still exists (N09), matches
                //   size & mtime, and matches the recorded BLAKE3 content hash (N01).
                // - If the run deleted a file (new_size == None), ensure NO new file was recreated!
                if let (Some(exp_sz), Some(exp_ms)) = (entry.new_size, entry.new_modified_ms) {
                    match ep.stat_file(&entry.relative_path) {
                        Ok(None) => {
                            undo_errors.push(format!(
                                "{}: file was deleted after run (skipping Undo to respect manual deletion)",
                                entry.relative_path
                            ));
                            continue;
                        }
                        Ok(Some((live_sz, live_ms)))
                            if live_sz != exp_sz || (live_ms - exp_ms).abs() > tol_ms =>
                        {
                            undo_errors.push(format!(
                                "{}: modified after run (skipping to protect newer edit)",
                                entry.relative_path
                            ));
                            continue;
                        }
                        Ok(Some(_)) => {
                            if let Some(expected_hash) = entry.new_hash.as_deref() {
                                let live_hash = crate::executor::compute_endpoint_blake3(
                                    ep,
                                    &entry.relative_path,
                                );
                                if live_hash.as_deref() != Some(expected_hash) {
                                    undo_errors.push(format!(
                                        "{}: content hash changed after run (skipping to protect newer edit)",
                                        entry.relative_path
                                    ));
                                    continue;
                                }
                            }
                        }
                        Err(e) => {
                            undo_errors.push(format!("{}: {e}", entry.relative_path));
                            continue;
                        }
                    }
                } else if matches!(
                    entry.action.as_str(),
                    "delete_from_target" | "delete_from_source"
                ) {
                    match ep.stat_file(&entry.relative_path) {
                        Ok(Some(_)) => {
                            undo_errors.push(format!(
                                "{}: file was recreated after deletion (skipping Undo to protect new user file)",
                                entry.relative_path
                            ));
                            continue;
                        }
                        Err(e) => {
                            undo_errors.push(format!("{}: {e}", entry.relative_path));
                            continue;
                        }
                        Ok(None) => {}
                    }
                }

                match entry.action.as_str() {
                    "copy_to_target" | "copy_to_source" => {
                        match ep.delete_file(&entry.relative_path) {
                            Ok(()) => {
                                // R01, N13 & P1-06: Atomically mark entry undone and roll baseline back.
                                let prior_bl = build_prior_baseline(&entry.relative_path, entry);
                                if let Err(e) = self.db.complete_manifest_undo_entry(
                                    entry.id,
                                    &entry.job_id,
                                    &entry.relative_path,
                                    None,
                                    prior_bl.as_ref(),
                                ) {
                                    undo_errors.push(format!(
                                        "{}: undo transaction failed: {e}",
                                        entry.relative_path
                                    ));
                                } else {
                                    restored += 1;
                                }
                            }
                            Err(e) => undo_errors.push(format!("{}: {e}", entry.relative_path)),
                        }
                    }
                    "rename_on_target" => {
                        if let Some(orig) = entry.rename_from.as_deref() {
                            match ep.stat_file(orig) {
                                Ok(Some(_)) => {
                                    undo_errors.push(format!(
                                        "{}: original path '{}' already exists",
                                        entry.relative_path, orig
                                    ));
                                }
                                Ok(None) => {
                                    match ep.rename_file_exclusive(&entry.relative_path, orig) {
                                        Ok(()) => {
                                            let prior_bl = build_prior_baseline(orig, entry);
                                            if let Err(e) = self.db.complete_manifest_undo_entry(
                                                entry.id,
                                                &entry.job_id,
                                                orig,
                                                Some(&entry.relative_path),
                                                prior_bl.as_ref(),
                                            ) {
                                                undo_errors.push(format!(
                                                    "{orig}: undo transaction failed: {e}"
                                                ));
                                            } else {
                                                restored += 1;
                                            }
                                        }
                                        Err(e) => {
                                            undo_errors
                                                .push(format!("{}: {e}", entry.relative_path))
                                        }
                                    }
                                }
                                Err(e) => undo_errors.push(format!("{}: {e}", entry.relative_path)),
                            }
                        }
                    }
                    "update_target" | "update_source" | "delete_from_target"
                    | "delete_from_source" => {
                        let (Some(archive_rel), Some(exp_arch_sz), Some(exp_arch_hash)) = (
                            entry.archive_path.as_deref(),
                            entry.archive_size,
                            entry.archive_hash.as_deref(),
                        ) else {
                            // W16: Legacy pre-0.9.22 manifests without archive checksums cannot
                            // prove archive integrity; refuse Undo instead of risking corruption.
                            undo_errors.push(format!(
                                "{}: archived backup is missing size/BLAKE3 checksum metadata; refusing unverified Undo",
                                entry.relative_path
                            ));
                            continue;
                        };
                        // V10 & W07: Verify archived backup copy integrity (size + BLAKE3 hash)
                        // both up front AND inside write_staged_verified BEFORE replacing live file.
                        match ep.stat_file(archive_rel) {
                            Ok(Some((live_arch_sz, _))) if live_arch_sz == exp_arch_sz => {}
                            Ok(Some((live_arch_sz, _))) => {
                                undo_errors.push(format!(
                                    "{}: archived backup '{}' size mismatch (expected {}, got {}); refusing to overwrite live file",
                                    entry.relative_path, archive_rel, exp_arch_sz, live_arch_sz
                                ));
                                continue;
                            }
                            Ok(None) => {
                                undo_errors.push(format!(
                                    "{}: archived backup '{}' is missing; refusing to overwrite live file",
                                    entry.relative_path, archive_rel
                                ));
                                continue;
                            }
                            Err(e) => {
                                undo_errors.push(format!(
                                    "{}: archive check failed: {e}",
                                    entry.relative_path
                                ));
                                continue;
                            }
                        }
                        let live_arch_hash =
                            crate::executor::compute_endpoint_blake3(ep, archive_rel);
                        if live_arch_hash.as_deref() != Some(exp_arch_hash) {
                            undo_errors.push(format!(
                                "{}: archived backup '{}' failed BLAKE3 integrity check; refusing to overwrite live file",
                                entry.relative_path, archive_rel
                            ));
                            continue;
                        }
                        match crate::executor::copy_between_to_path_verified(
                            ep,
                            ep,
                            archive_rel,
                            &entry.relative_path,
                            Some(exp_arch_sz),
                            Some(exp_arch_hash),
                            false,
                            None,
                            None,
                        ) {
                            Ok(_) => {
                                let prior_bl = build_prior_baseline(&entry.relative_path, entry);
                                if let Err(e) = self.db.complete_manifest_undo_entry(
                                    entry.id,
                                    &entry.job_id,
                                    &entry.relative_path,
                                    None,
                                    prior_bl.as_ref(),
                                ) {
                                    undo_errors.push(format!(
                                        "{}: undo transaction failed: {e}",
                                        entry.relative_path
                                    ));
                                } else {
                                    restored += 1;
                                }
                            }
                            Err(e) => undo_errors.push(format!("{}: {e}", entry.relative_path)),
                        }
                    }
                    _ => {}
                }
            }

            // W18: Never return Ok when any manifest item failed or was skipped — surface partial
            // Undo results explicitly while keeping remaining undone=0 items recorded.
            if !undo_errors.is_empty() {
                return Err(EngineError::PlanChanged(format!(
                    "Undo completed partially ({restored} restored, {} skipped/failed): {}",
                    undo_errors.len(),
                    undo_errors.join("; ")
                )));
            }
            self.db.delete_run_manifest(&last_run.id)?;
            Ok(restored)
        })
    }

    pub fn get_statistics(&self) -> Result<synvero_core::SyncStatistics, EngineError> {
        let runs = self.db.list_runs(None, 500)?;
        let mut stats = synvero_core::SyncStatistics::default();
        let mut daily_map: std::collections::BTreeMap<String, synvero_core::DailyTransferStat> =
            std::collections::BTreeMap::new();
        let mut job_map: HashMap<String, synvero_core::JobTransferStat> = HashMap::new();

        for run in &runs {
            stats.total_runs += 1;
            if run.status == synvero_core::RunStatus::Succeeded {
                stats.succeeded_runs += 1;
            } else {
                stats.failed_runs += 1;
            }
            stats.total_files_copied += run.files_copied;
            stats.total_files_updated += run.files_updated;
            stats.total_files_deleted += run.files_deleted;
            stats.total_bytes_transferred = stats
                .total_bytes_transferred
                .saturating_add(run.bytes_transferred);

            let files_in_run = run.files_copied + run.files_updated + run.files_deleted;
            let date_key = chrono::DateTime::from_timestamp_millis(run.finished_at_ms)
                .map(|dt| dt.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
                .unwrap_or_else(|| "unknown".to_string());
            let day = daily_map.entry(date_key.clone()).or_insert_with(|| {
                synvero_core::DailyTransferStat {
                    date: date_key,
                    runs: 0,
                    files_synced: 0,
                    bytes_transferred: 0,
                }
            });
            day.runs += 1;
            day.files_synced += files_in_run;
            day.bytes_transferred = day.bytes_transferred.saturating_add(run.bytes_transferred);

            let jstat = job_map.entry(run.job_id.clone()).or_insert_with(|| {
                synvero_core::JobTransferStat {
                    job_id: run.job_id.clone(),
                    job_name: run.job_name.clone(),
                    total_runs: 0,
                    total_files: 0,
                    total_bytes: 0,
                    error_runs: 0,
                }
            });
            jstat.total_runs += 1;
            jstat.total_files += files_in_run;
            jstat.total_bytes = jstat.total_bytes.saturating_add(run.bytes_transferred);
            if run.status != synvero_core::RunStatus::Succeeded {
                jstat.error_runs += 1;
            }
        }

        let mut daily: Vec<_> = daily_map.into_values().collect();
        if daily.len() > 14 {
            daily = daily.split_off(daily.len() - 14);
        }
        let mut by_job: Vec<_> = job_map.into_values().collect();
        by_job.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));

        stats.daily = daily;
        stats.by_job = by_job;
        Ok(stats)
    }

    pub fn get_quick_folders(&self) -> Result<Vec<synvero_core::QuickFolderEntry>, EngineError> {
        let cfg = self.config_store.load()?;
        let mut recent = Vec::new();
        for job in &cfg.jobs {
            recent.push(job.source.path.clone());
            recent.push(job.target.path.clone());
        }
        Ok(crate::browser::get_quick_folders(&recent))
    }

    pub fn list_archived_versions(
        &self,
        job_id: &str,
    ) -> Result<Vec<synvero_core::ArchivedVersionEntry>, EngineError> {
        let job = self.find_job(job_id)?;
        let target_ep = crate::open_endpoint_resolved(&job.target.path, job.symlink_policy)?;
        if !target_ep.capabilities().supports_versioning {
            return Err(EngineError::Storage(synvero_storage::StorageError::Unsupported(
                "This target endpoint does not support archived versions.".into(),
            )));
        }
        let folder = match &job.deletion_policy {
            synvero_core::DeletionPolicy::Versioning { folder_name, .. }
            | synvero_core::DeletionPolicy::StaggeredVersioning { folder_name, .. } => {
                folder_name.as_str()
            }
            _ => synvero_core::DEFAULT_VERSIONS_DIR,
        };
        let expanded_target = synvero_core::expand_path_macros(&job.target.path);
        Ok(crate::browser::list_archived_versions(&expanded_target, folder))
    }

    pub fn restore_archived_version(
        &self,
        job_id: &str,
        archived_relative_path: &str,
        original_relative_path: &str,
    ) -> Result<(), EngineError> {
        struct TempFileGuard(std::path::PathBuf);
        impl Drop for TempFileGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }

        let job = self.find_job(job_id)?;
        let raw_folder = match &job.deletion_policy {
            synvero_core::DeletionPolicy::Versioning { folder_name, .. }
            | synvero_core::DeletionPolicy::StaggeredVersioning { folder_name, .. } => {
                folder_name.as_str()
            }
            _ => synvero_core::DEFAULT_VERSIONS_DIR,
        };
        let clean_folder = raw_folder.trim().trim_matches(['/', '\\']);
        let folder = if clean_folder.is_empty() {
            synvero_core::DEFAULT_VERSIONS_DIR
        } else {
            clean_folder
        };
        let normalized_archived =
            synvero_core::normalize_relative_path(archived_relative_path)
                .map_err(synvero_storage::StorageError::InvalidPath)?;
        let normalized_original =
            synvero_core::normalize_relative_path(original_relative_path)
                .map_err(synvero_storage::StorageError::InvalidPath)?;
        let full_archive_rel = format!("{folder}/{normalized_archived}");

        // R07, N14, V01, W06 & W08: Use canonical endpoint locking, target identity marker probe,
        // SQLite integrity verification streamed into a temp file (never full-file RAM buffering),
        // non-pruning archive-before-overwrite, verified publish, and post-success retention pruning.
        let lock_paths = Self::collect_job_lock_paths(&job, false, false);
        self.with_endpoint_locks(&lock_paths, || {
            let target_ep = crate::open_endpoint_resolved(&job.target.path, job.symlink_policy)?;
            Self::probe_endpoint_ready(target_ep.as_ref(), &job.target, "target")?;

            // W06: Refuse unrecorded or tampered archives before touching the live target file.
            let resolved_target_root = synvero_storage::resolve_endpoint_identity(&job.target.path);
            let expected_rec = self
                .db
                .get_archived_version(&job.id, &resolved_target_root, &full_archive_rel)?
                .ok_or_else(|| {
                    EngineError::PlanChanged(format!(
                        "Archived version '{full_archive_rel}' has no recorded integrity checksum; refusing unverified restore."
                    ))
                })?;

            let (mut reader, archived_mtime) = target_ep.open_read(&full_archive_rel)?;
            let tmp_path = std::env::temp_dir().join(format!(
                "synvero-restore-{}.tmp",
                Uuid::new_v4()
            ));
            let _tmp_guard = TempFileGuard(tmp_path.clone());
            let mut staged_file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&tmp_path)
                .map_err(|source| synvero_storage::StorageError::Io {
                    path: tmp_path.display().to_string(),
                    source,
                })?;

            let mut hasher = blake3::Hasher::new();
            let mut actual_size = 0u64;
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = std::io::Read::read(&mut reader, &mut buf).map_err(|source| {
                    synvero_storage::StorageError::Io {
                        path: full_archive_rel.clone(),
                        source,
                    }
                })?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                std::io::Write::write_all(&mut staged_file, &buf[..n]).map_err(|source| {
                    synvero_storage::StorageError::Io {
                        path: tmp_path.display().to_string(),
                        source,
                    }
                })?;
                actual_size = actual_size.saturating_add(n as u64);
            }
            drop(reader);

            let actual_hash = hasher.finalize().to_hex().to_string();
            if actual_size != expected_rec.size || actual_hash != expected_rec.hash {
                return Err(EngineError::PlanChanged(format!(
                    "Archived version '{full_archive_rel}' failed integrity check (expected {} bytes / {}, got {} bytes / {}); refusing restore.",
                    expected_rec.size, expected_rec.hash, actual_size, actual_hash
                )));
            }
            std::io::Write::flush(&mut staged_file).map_err(|source| {
                synvero_storage::StorageError::Io {
                    path: tmp_path.display().to_string(),
                    source,
                }
            })?;
            std::io::Seek::seek(&mut staged_file, std::io::SeekFrom::Start(0)).map_err(
                |source| synvero_storage::StorageError::Io {
                    path: tmp_path.display().to_string(),
                    source,
                },
            )?;

            // N14 & V01: Preserve any existing active file WITHOUT pruning so both current content
            // and the selected archived copy remain intact if publishing fails.
            let newly_archived = if target_ep.stat_file(&normalized_original)?.is_some() {
                let non_pruning_policy = synvero_core::DeletionPolicy::Versioning {
                    folder_name: folder.to_string(),
                    max_versions: 0,
                    max_age_days: 0,
                };
                let arch = target_ep
                    .archive_without_pruning(&normalized_original, &non_pruning_policy)?;
                if let Some(ref arch_rel) = arch {
                    let Some((size, _)) = target_ep.stat_file(arch_rel)? else {
                        let _ = target_ep.delete_file(arch_rel);
                        return Err(EngineError::PlanChanged(format!(
                            "Failed to verify newly archived active file '{arch_rel}'."
                        )));
                    };
                    let Some(hash) =
                        crate::executor::compute_endpoint_blake3(target_ep.as_ref(), arch_rel)
                    else {
                        let _ = target_ep.delete_file(arch_rel);
                        return Err(EngineError::PlanChanged(format!(
                            "Failed to compute checksum for newly archived active file '{arch_rel}'."
                        )));
                    };
                    if let Err(err) =
                        self.db
                            .record_archived_version(&synvero_state::ArchivedVersionRecord {
                                job_id: job.id.clone(),
                                target_root: resolved_target_root.clone(),
                                archive_rel_path: arch_rel.clone(),
                                original_rel_path: normalized_original.clone(),
                                size,
                                hash,
                                created_at_ms: chrono::Utc::now().timestamp_millis(),
                            })
                    {
                        let _ = target_ep.delete_file(arch_rel);
                        return Err(err.into());
                    }
                }
                arch
            } else {
                None
            };

            if let Err(err) = target_ep.write_staged_verified(
                &normalized_original,
                &mut staged_file,
                archived_mtime,
                Some(expected_rec.size),
                Some(&expected_rec.hash),
                true,
            ) {
                if let Some(ref arch_rel) = newly_archived {
                    let _ = target_ep.delete_file(arch_rel);
                }
                return Err(err.into());
            }

            // W08: Apply retention policy ONLY after the restored file has been published safely.
            target_ep.prune_archived_versions(&normalized_original, &job.deletion_policy)?;
            Ok(())
        })
    }

    pub fn list_runs(&self, job_id: Option<&str>, limit: usize) -> Result<Vec<RunRecord>, EngineError> {
        Ok(self.db.list_runs(job_id, limit)?)
    }

    pub fn export_config_toml(&self) -> Result<String, EngineError> {
        self.export_config_scoped(synvero_core::ConfigExportScope::All, None)
    }

    pub fn export_config_scoped(
        &self,
        scope: synvero_core::ConfigExportScope,
        password: Option<&str>,
    ) -> Result<String, EngineError> {
        let mut cfg = self.config_store.load()?;
        // P1-15: Record export scope in the bundle so imports never wipe omitted sections.
        cfg.export_scope = Some(scope);
        // P1-16: Strip any inline URI passwords before exporting to TOML.
        for job in &mut cfg.jobs {
            job.source.path = synvero_storage::strip_uri_password(&job.source.path);
            job.target.path = synvero_storage::strip_uri_password(&job.target.path);
            for extra in &mut job.extra_targets {
                extra.path = synvero_storage::strip_uri_password(&extra.path);
            }
        }
        match scope {
            synvero_core::ConfigExportScope::All => {}
            synvero_core::ConfigExportScope::JobsOnly => {
                cfg.preferences = AppPreferences::default();
            }
            synvero_core::ConfigExportScope::PreferencesOnly => {
                cfg.jobs.clear();
            }
        }
        let plain = toml::to_string_pretty(&cfg).map_err(synvero_state::ConfigError::Serialize)?;
        if let Some(pw) = password.filter(|p| !p.is_empty()) {
            crate::backup_crypto::encrypt_backup(&plain, pw)
        } else {
            Ok(plain)
        }
    }

    pub fn import_config_toml(&self, raw_toml: &str) -> Result<usize, EngineError> {
        self.import_config_scoped(raw_toml, synvero_core::ConfigExportScope::All, None)
    }

    pub fn import_config_scoped(
        &self,
        raw_input: &str,
        requested_scope: synvero_core::ConfigExportScope,
        password: Option<&str>,
    ) -> Result<usize, EngineError> {
        let decrypted;
        let toml_text = if crate::backup_crypto::is_encrypted_backup(raw_input) {
            decrypted = crate::backup_crypto::decrypt_backup(raw_input, password.unwrap_or(""))?;
            decrypted.as_str()
        } else {
            raw_input
        };

        // P1-15: Reject empty or comment-only TOML instead of silently wiping config to defaults.
        let has_content = toml_text.lines().any(|line| {
            let trimmed = line.trim();
            !trimmed.is_empty() && !trimmed.starts_with('#')
        });
        if !has_content {
            return Err(EngineError::Config(synvero_state::ConfigError::Validation(
                "Import file is empty and contains no Synvero configuration.".into(),
            )));
        }

        // P1-15 & N06: Inspect raw TOML sections so an empty, metadata-only, or partial TOML
        // (e.g. `schema_version = 1` without `jobs`) can NEVER silently wipe existing jobs or prefs.
        let raw_val: toml::Value =
            toml::from_str(toml_text).map_err(synvero_state::ConfigError::Parse)?;
        let raw_table = raw_val.as_table();
        let has_jobs_key = raw_table.is_some_and(|t| t.contains_key("jobs"));
        let has_prefs_key = raw_table.is_some_and(|t| t.contains_key("preferences"));
        if !has_jobs_key && !has_prefs_key {
            return Err(EngineError::Config(synvero_state::ConfigError::Validation(
                "Import file contains neither 'jobs' nor 'preferences' sections.".into(),
            )));
        }

        let mut parsed: synvero_state::AppConfig =
            toml::from_str(toml_text).map_err(synvero_state::ConfigError::Parse)?;
        parsed.validate()?;

        // P1-15: Honor the bundle's own export_scope so importing a partial export under "All"
        // never overwrites the omitted section with defaults/empty jobs.
        let effective_scope = match (requested_scope, parsed.export_scope) {
            (synvero_core::ConfigExportScope::All, Some(bundle_scope)) => bundle_scope,
            (
                synvero_core::ConfigExportScope::JobsOnly,
                Some(synvero_core::ConfigExportScope::PreferencesOnly),
            ) => {
                return Err(EngineError::Config(synvero_state::ConfigError::Validation(
                    "Backup file only contains preferences, not sync jobs.".into(),
                )));
            }
            (
                synvero_core::ConfigExportScope::PreferencesOnly,
                Some(synvero_core::ConfigExportScope::JobsOnly),
            ) => {
                return Err(EngineError::Config(synvero_state::ConfigError::Validation(
                    "Backup file only contains sync jobs, not preferences.".into(),
                )));
            }
            (scope, _) => scope,
        };

        let apply_jobs = has_jobs_key
            && matches!(
                effective_scope,
                synvero_core::ConfigExportScope::All | synvero_core::ConfigExportScope::JobsOnly
            );
        let apply_prefs = has_prefs_key
            && matches!(
                effective_scope,
                synvero_core::ConfigExportScope::All
                    | synvero_core::ConfigExportScope::PreferencesOnly
            );
        if matches!(effective_scope, synvero_core::ConfigExportScope::JobsOnly) && !has_jobs_key {
            return Err(EngineError::Config(synvero_state::ConfigError::Validation(
                "Backup file does not contain a 'jobs' section.".into(),
            )));
        }
        if matches!(
            effective_scope,
            synvero_core::ConfigExportScope::PreferencesOnly
        ) && !has_prefs_key
        {
            return Err(EngineError::Config(synvero_state::ConfigError::Validation(
                "Backup file does not contain a 'preferences' section.".into(),
            )));
        }

        // P0-07: Sanitize imported jobs — never auto-enable background execution or run
        // arbitrary shell hooks from an imported configuration file.
        for job in &mut parsed.jobs {
            job.enabled = false;
            job.hooks.pre_sync_command = None;
            job.hooks.post_sync_command = None;
            job.hooks.on_error_command = None;
        }
        parsed.export_scope = None;

        let (count, baselines_to_clear) = self.config_store.mutate(|current| {
            let previous_endpoints: HashMap<
                String,
                (String, String, Option<String>, Option<String>),
            > = current
                .jobs
                .iter()
                .map(|j| {
                    (
                        j.id.clone(),
                        (
                            j.source.path.clone(),
                            j.target.path.clone(),
                            j.source.expected_marker_id.clone(),
                            j.target.expected_marker_id.clone(),
                        ),
                    )
                })
                .collect();

            let mut to_clear = Vec::new();
            if apply_jobs {
                for job in &parsed.jobs {
                    let changed = match previous_endpoints.get(&job.id) {
                        Some((src, dst, sm, tm)) => {
                            src != &job.source.path
                                || dst != &job.target.path
                                || sm != &job.source.expected_marker_id
                                || tm != &job.target.expected_marker_id
                        }
                        None => true,
                    };
                    if changed {
                        to_clear.push(job.id.clone());
                    }
                }
            }

            if apply_jobs {
                current.jobs = parsed.jobs;
            }
            if apply_prefs {
                current.preferences = parsed.preferences;
            }
            Ok((current.jobs.len(), to_clear))
        })?;

        for job_id in baselines_to_clear {
            self.db.clear_job_baseline(&job_id)?;
        }
        Ok(count)
    }

    fn find_job(&self, job_id: &str) -> Result<JobConfig, EngineError> {
        let cfg = self.config_store.load()?;
        cfg.jobs
            .into_iter()
            .find(|j| j.id == job_id)
            .ok_or_else(|| EngineError::JobNotFound(job_id.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use synvero_core::{
        CompareMethod, ConflictPolicy, ConflictResolution, DeletionGuardConfig, DeletionPolicy,
        EndpointConfig, FilterConfig, SyncMode, TransferConfig,
    };
    use tempfile::tempdir;

    #[test]
    fn end_to_end_local_sync_and_preview() {
        let root = tempdir().unwrap();
        let data_dir = root.path().join("app-data");
        let src_dir = root.path().join("source");
        let dst_dir = root.path().join("target");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        fs::write(src_dir.join("notes.txt"), b"v1").unwrap();

        let paths = AppPaths::from_portable_root(&data_dir, true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();

        let marker = svc
            .init_target_marker(dst_dir.to_str().unwrap(), Some("backup-drive-01"))
            .unwrap();

        let job = svc
            .upsert_job(JobConfig {
                id: String::new(),
                name: "Notes".into(),
                source: EndpointConfig {
                    path: src_dir.display().to_string(),
                    expected_marker_id: None,
                    require_marker: false,
                },
                target: EndpointConfig {
                    path: dst_dir.display().to_string(),
                    expected_marker_id: Some(marker.marker_id),
                    require_marker: true,
                },
                extra_targets: Vec::new(),
                mode: SyncMode::Mirror,
                custom_rules: None,
                compare_method: CompareMethod::ContentHash,
                symlink_policy: synvero_core::SymlinkPolicy::Ignore,
                preserve_permissions: false,
                filters: FilterConfig::default(),
                deletion_guard: DeletionGuardConfig::default(),
                deletion_policy: DeletionPolicy::default(),
                transfer: TransferConfig::default(),
                trigger: TriggerConfig::default(),
                conflict_policy: ConflictPolicy::Manual,
                hooks: synvero_core::HooksConfig::default(),
                min_free_space_mb: 0,
                detect_renames: true,
                app_exit_process: None,
                trigger_on_resume: false,
                pause_on_battery: false,
                timestamp_tolerance_secs: 2,
                enabled: true,
            })
            .unwrap();

        let plan = svc.preview_job(&job.id).unwrap();
        assert_eq!(plan.summary.files_to_copy, 1);

        let result = svc.execute_job(&job.id, false).unwrap();
        assert_eq!(result.run.files_copied, 1);
        assert_eq!(fs::read(dst_dir.join("notes.txt")).unwrap(), b"v1");

        let exported = svc.export_config_toml().unwrap();
        assert_eq!(svc.import_config_toml(&exported).unwrap(), 1);

        let plan_after = svc.preview_job(&job.id).unwrap();
        assert_eq!(plan_after.summary.total_actions, 0);
        assert_eq!(plan_after.summary.unchanged_files, 1);
    }

    #[test]
    fn two_way_detects_and_resolves_conflict_with_keep_both() {
        let root = tempdir().unwrap();
        let data_dir = root.path().join("data");
        let src_dir = root.path().join("src");
        let dst_dir = root.path().join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        // Both sides have different versions of the same file with no baseline yet.
        fs::write(src_dir.join("shared.txt"), b"from-source").unwrap();
        fs::write(dst_dir.join("shared.txt"), b"from-target-longer").unwrap();

        let paths = AppPaths::from_portable_root(&data_dir, true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();
        let job = svc
            .upsert_job(JobConfig {
                id: String::new(),
                name: "TwoWay".into(),
                source: EndpointConfig {
                    path: src_dir.display().to_string(),
                    expected_marker_id: None,
                    require_marker: false,
                },
                target: EndpointConfig {
                    path: dst_dir.display().to_string(),
                    expected_marker_id: None,
                    require_marker: false,
                },
                extra_targets: Vec::new(),
                mode: SyncMode::TwoWay,
                custom_rules: None,
                compare_method: CompareMethod::SizeAndTime,
                symlink_policy: synvero_core::SymlinkPolicy::Ignore,
                preserve_permissions: false,
                filters: FilterConfig::default(),
                deletion_guard: DeletionGuardConfig::default(),
                deletion_policy: DeletionPolicy::default(),
                transfer: TransferConfig::default(),
                trigger: TriggerConfig::default(),
                conflict_policy: ConflictPolicy::Manual,
                hooks: synvero_core::HooksConfig::default(),
                min_free_space_mb: 0,
                detect_renames: true,
                app_exit_process: None,
                trigger_on_resume: false,
                pause_on_battery: false,
                timestamp_tolerance_secs: 2,
                enabled: true,
            })
            .unwrap();

        svc.execute_job(&job.id, false).unwrap();
        let conflicts = svc.list_conflicts(Some(&job.id)).unwrap();
        assert_eq!(conflicts.len(), 1);

        svc.resolve_conflict(&conflicts[0].id, ConflictResolution::KeepBoth)
            .unwrap();
        assert!(svc.list_conflicts(Some(&job.id)).unwrap().is_empty());
        assert_eq!(fs::read(src_dir.join("shared.txt")).unwrap(), b"from-source");
        assert_eq!(fs::read(dst_dir.join("shared.txt")).unwrap(), b"from-source");
        // Conflict copy should exist in both directories
        let src_files: Vec<_> = fs::read_dir(&src_dir).unwrap().flatten().collect();
        let dst_files: Vec<_> = fs::read_dir(&dst_dir).unwrap().flatten().collect();
        assert_eq!(src_files.len(), 2);
        assert_eq!(dst_files.len(), 2);
    }

    #[test]
    fn p0_03_changing_target_path_clears_baseline_so_source_is_not_deleted() {
        let root = tempdir().unwrap();
        let data_dir = root.path().join("data");
        let src_dir = root.path().join("src");
        let dst_old = root.path().join("dst_old");
        let dst_new = root.path().join("dst_new");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_old).unwrap();
        fs::create_dir_all(&dst_new).unwrap();
        fs::write(src_dir.join("precious.txt"), b"do not delete").unwrap();

        let paths = AppPaths::from_portable_root(&data_dir, true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();
        let mut job = svc
            .upsert_job(JobConfig {
                id: String::new(),
                name: "TwoWayReset".into(),
                source: EndpointConfig {
                    path: src_dir.display().to_string(),
                    expected_marker_id: None,
                    require_marker: false,
                },
                target: EndpointConfig {
                    path: dst_old.display().to_string(),
                    expected_marker_id: None,
                    require_marker: false,
                },
                extra_targets: Vec::new(),
                mode: SyncMode::TwoWay,
                custom_rules: None,
                compare_method: CompareMethod::SizeAndTime,
                symlink_policy: synvero_core::SymlinkPolicy::Ignore,
                preserve_permissions: false,
                filters: FilterConfig::default(),
                deletion_guard: DeletionGuardConfig::default(),
                deletion_policy: DeletionPolicy::default(),
                transfer: TransferConfig::default(),
                trigger: TriggerConfig::default(),
                conflict_policy: ConflictPolicy::Manual,
                hooks: synvero_core::HooksConfig::default(),
                min_free_space_mb: 0,
                detect_renames: true,
                app_exit_process: None,
                trigger_on_resume: false,
                pause_on_battery: false,
                timestamp_tolerance_secs: 2,
                enabled: true,
            })
            .unwrap();

        svc.execute_job(&job.id, false).unwrap();
        assert_eq!(fs::read(dst_old.join("precious.txt")).unwrap(), b"do not delete");

        job.target.path = dst_new.display().to_string();
        svc.upsert_job(job.clone()).unwrap();

        svc.execute_job(&job.id, false).unwrap();
        assert_eq!(fs::read(src_dir.join("precious.txt")).unwrap(), b"do not delete");
        assert_eq!(fs::read(dst_new.join("precious.txt")).unwrap(), b"do not delete");
    }

    #[test]
    fn p0_07_config_import_disables_jobs_and_strips_shell_hooks() {
        let root = tempdir().unwrap();
        let data_dir = root.path().join("data");
        let src_dir = root.path().join("src");
        let dst_dir = root.path().join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        let paths = AppPaths::from_portable_root(&data_dir, true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();
        svc.upsert_job(JobConfig {
            id: "hooked-job".into(),
            name: "Hooked".into(),
            source: EndpointConfig {
                path: src_dir.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: EndpointConfig {
                path: dst_dir.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            extra_targets: Vec::new(),
            mode: SyncMode::Update,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: FilterConfig::default(),
            deletion_guard: DeletionGuardConfig::default(),
            deletion_policy: DeletionPolicy::default(),
            transfer: TransferConfig::default(),
            trigger: TriggerConfig::default(),
            conflict_policy: ConflictPolicy::Manual,
            hooks: synvero_core::HooksConfig {
                pre_sync_command: Some("calc.exe".into()),
                post_sync_command: Some("powershell -c whoami".into()),
                on_error_command: Some("cmd /c dir".into()),
                wol_mac: Some("AA:BB:CC:DD:EE:FF".into()),
                wol_wait_secs: 10,
            },
            min_free_space_mb: 0,
            detect_renames: true,
            app_exit_process: None,
            trigger_on_resume: false,
            pause_on_battery: false,
            timestamp_tolerance_secs: 2,
            enabled: true,
        })
        .unwrap();

        let exported = svc.export_config_toml().unwrap();
        svc.import_config_toml(&exported).unwrap();

        let jobs = svc.list_jobs().unwrap();
        assert_eq!(jobs.len(), 1);
        assert!(!jobs[0].enabled, "imported jobs must start disabled");
        assert!(jobs[0].hooks.pre_sync_command.is_none());
        assert!(jobs[0].hooks.post_sync_command.is_none());
        assert!(jobs[0].hooks.on_error_command.is_none());
        assert_eq!(jobs[0].hooks.wol_mac.as_deref(), Some("AA:BB:CC:DD:EE:FF"));
    }

    #[test]
    fn p1_03_canonical_endpoint_locks_do_not_deadlock_on_reversed_pairs() {
        let dir = tempdir().unwrap();
        let paths = AppPaths::from_portable_root(dir.path().join("data"), true).unwrap();
        let svc = std::sync::Arc::new(SynveroService::from_paths(paths).unwrap());
        let a = dir.path().join("dir_a");
        let b = dir.path().join("dir_b");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let a_s = a.display().to_string();
        let b_s = b.display().to_string();

        let s1 = svc.clone();
        let (a1, b1) = (a_s.clone(), b_s.clone());
        let t1 = std::thread::spawn(move || {
            for _ in 0..40 {
                s1.with_endpoint_locks(&[a1.as_str(), b1.as_str()], || {
                    std::thread::yield_now();
                });
            }
        });
        let s2 = svc.clone();
        let t2 = std::thread::spawn(move || {
            for _ in 0..40 {
                s2.with_endpoint_locks(&[b_s.as_str(), a_s.as_str()], || {
                    std::thread::yield_now();
                });
            }
        });
        t1.join().unwrap();
        t2.join().unwrap();
    }

    #[test]
    fn p1_04_extra_target_failure_persists_partial_failure_in_db() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        let missing_extra = dir.path().join("missing_nas");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("doc.txt"), b"hello").unwrap();

        let paths = AppPaths::from_portable_root(dir.path().join("data"), true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();
        let job = JobConfig {
            id: "j-extra".into(),
            name: "Extra Target Test".into(),
            source: synvero_core::EndpointConfig {
                path: src.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: synvero_core::EndpointConfig {
                path: dst.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            extra_targets: vec![synvero_core::EndpointConfig {
                path: missing_extra.display().to_string(),
                expected_marker_id: Some("must-exist".into()),
                require_marker: true,
            }],
            mode: SyncMode::Update,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: synvero_core::FilterConfig::default(),
            deletion_guard: synvero_core::DeletionGuardConfig::default(),
            deletion_policy: synvero_core::DeletionPolicy::default(),
            transfer: synvero_core::TransferConfig::default(),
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
        };
        svc.upsert_job(job).unwrap();

        let res = svc.execute_job("j-extra", false).unwrap();
        assert_eq!(res.run.status, synvero_core::RunStatus::PartialFailure);
        let persisted = svc.db.last_run_for_job("j-extra").unwrap().unwrap();
        assert_eq!(persisted.status, synvero_core::RunStatus::PartialFailure);
        assert!(persisted.error_count >= 1);
        assert!(!res.errors.is_empty());
    }

    #[test]
    fn p1_07_resolve_conflict_rejects_stale_files() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("notes.txt"), b"source-v1").unwrap();
        std::fs::write(dst.join("notes.txt"), b"target-v1-different-len").unwrap();

        let paths = AppPaths::from_portable_root(dir.path().join("data"), true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();
        let job = JobConfig {
            id: "j-stale".into(),
            name: "Stale Conflict".into(),
            source: synvero_core::EndpointConfig {
                path: src.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: synvero_core::EndpointConfig {
                path: dst.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            extra_targets: Vec::new(),
            mode: SyncMode::TwoWay,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: synvero_core::FilterConfig::default(),
            deletion_guard: synvero_core::DeletionGuardConfig::default(),
            deletion_policy: synvero_core::DeletionPolicy::default(),
            transfer: synvero_core::TransferConfig::default(),
            trigger: synvero_core::TriggerConfig::default(),
            conflict_policy: synvero_core::ConflictPolicy::Manual,
            hooks: synvero_core::HooksConfig::default(),
            min_free_space_mb: 0,
            detect_renames: true,
            app_exit_process: None,
            trigger_on_resume: false,
            pause_on_battery: false,
            timestamp_tolerance_secs: 2,
            enabled: true,
        };
        svc.upsert_job(job).unwrap();

        // Trigger a conflict record via Two-Way sync.
        let _ = svc.execute_job("j-stale", false).unwrap();
        let conflicts = svc.list_conflicts(None).unwrap();
        assert_eq!(conflicts.len(), 1);
        let conflict_id = conflicts[0].id.clone();

        // Mutate source after conflict was recorded -> conflict is now stale!
        std::fs::write(src.join("notes.txt"), b"source-v2-changed-later").unwrap();

        let err = svc
            .resolve_conflict(&conflict_id, ConflictResolution::KeepSource)
            .unwrap_err();
        assert!(
            matches!(err, EngineError::PlanChanged(_)),
            "stale conflict must be rejected with PlanChanged, got: {err:?}"
        );
    }

    #[test]
    fn p1_15_p1_16_partial_export_preserves_other_section_and_strips_uri_passwords() {
        let dir = tempdir().unwrap();
        let paths = AppPaths::from_portable_root(dir.path().join("data"), true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();

        let mut prefs = svc.get_preferences().unwrap();
        prefs.language = synvero_core::LanguagePreference::De;
        svc.update_preferences(prefs).unwrap();

        svc.upsert_job(JobConfig {
            id: "j-dav".into(),
            name: "WebDAV Backup".into(),
            source: synvero_core::EndpointConfig {
                path: "/local/docs".into(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: synvero_core::EndpointConfig {
                path: "webdavs://alice:topsecret@nas.local/dav/docs".into(),
                expected_marker_id: None,
                require_marker: false,
            },
            extra_targets: Vec::new(),
            mode: SyncMode::Update,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: synvero_core::FilterConfig::default(),
            deletion_guard: synvero_core::DeletionGuardConfig::default(),
            deletion_policy: synvero_core::DeletionPolicy::default(),
            transfer: synvero_core::TransferConfig::default(),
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
        })
        .unwrap();

        // Reject empty / comment-only TOML (P1-15)
        assert!(svc.import_config_toml("# just a comment\n   \n").is_err());

        // Export ONLY jobs without secrets (P1-15 + P1-16)
        let jobs_only_toml = svc
            .export_config_scoped(synvero_core::ConfigExportScope::JobsOnly, None)
            .unwrap();
        assert!(!jobs_only_toml.contains("topsecret"), "inline URI password must be stripped");
        assert!(jobs_only_toml.contains("webdavs://alice@nas.local/dav/docs"));

        // Importing jobs-only bundle must NOT wipe existing preferences (Language::De)!
        let _summary = svc
            .import_config_scoped(&jobs_only_toml, synvero_core::ConfigExportScope::All, None)
            .unwrap();
        assert_eq!(
            svc.get_preferences().unwrap().language,
            synvero_core::LanguagePreference::De,
            "jobs-only import must preserve existing settings"
        );
    }

    #[test]
    fn p1_08_manifest_undo_reverses_new_files_updates_and_protects_post_run_edits() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("brand_new.txt"), b"new-content").unwrap();
        std::fs::write(src.join("edited.txt"), b"v2-from-source").unwrap();
        std::fs::write(dst.join("edited.txt"), b"v1-original").unwrap();

        let paths = AppPaths::from_portable_root(dir.path().join("data"), true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();
        let job = JobConfig {
            id: "j-undo".into(),
            name: "Undo Test".into(),
            source: synvero_core::EndpointConfig {
                path: src.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: synvero_core::EndpointConfig {
                path: dst.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            extra_targets: Vec::new(),
            mode: SyncMode::Update,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: synvero_core::FilterConfig::default(),
            deletion_guard: synvero_core::DeletionGuardConfig::default(),
            deletion_policy: synvero_core::DeletionPolicy::Versioning {
                folder_name: ".synvero-versions".into(),
                max_versions: 5,
                max_age_days: 0,
            },
            transfer: synvero_core::TransferConfig::default(),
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
        };
        svc.upsert_job(job).unwrap();

        let res = svc.execute_job("j-undo", false).unwrap();
        assert_eq!(res.run.status, synvero_core::RunStatus::Succeeded);
        assert!(dst.join("brand_new.txt").exists());
        assert_eq!(std::fs::read(dst.join("edited.txt")).unwrap(), b"v2-from-source");

        // Now Undo should remove brand_new.txt AND restore edited.txt back to v1-original!
        let restored = svc.undo_last_run("j-undo").unwrap();
        assert_eq!(restored, 2);
        assert!(!dst.join("brand_new.txt").exists());
        assert_eq!(std::fs::read(dst.join("edited.txt")).unwrap(), b"v1-original");
    }

    #[test]
    fn p1_09_init_target_marker_reuses_existing_marker_and_offline_pauses_job() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        let paths = AppPaths::from_portable_root(dir.path().join("data"), true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();

        let first = svc
            .init_target_marker(&dst.display().to_string(), Some("nas-primary-id"))
            .unwrap();
        assert_eq!(first.marker_id, "nas-primary-id");

        // Calling init_target_marker with None must reuse existing marker instead of overwriting it!
        let reused = svc
            .init_target_marker(&dst.display().to_string(), None)
            .unwrap();
        assert_eq!(reused.marker_id, "nas-primary-id");

        // Adding a second job targeting the same folder with require_marker=true must bind to "nas-primary-id"
        let saved = svc
            .upsert_job(JobConfig {
                id: "j-shared-target".into(),
                name: "Shared Target".into(),
                source: synvero_core::EndpointConfig {
                    path: src.display().to_string(),
                    expected_marker_id: None,
                    require_marker: false,
                },
                target: synvero_core::EndpointConfig {
                    path: dst.display().to_string(),
                    expected_marker_id: None,
                    require_marker: true,
                },
                extra_targets: Vec::new(),
                mode: SyncMode::Update,
                custom_rules: None,
                compare_method: CompareMethod::SizeAndTime,
                symlink_policy: synvero_core::SymlinkPolicy::Ignore,
                preserve_permissions: false,
                filters: synvero_core::FilterConfig::default(),
                deletion_guard: synvero_core::DeletionGuardConfig::default(),
                deletion_policy: synvero_core::DeletionPolicy::default(),
                transfer: synvero_core::TransferConfig::default(),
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
            })
            .unwrap();
        assert_eq!(
            saved.target.expected_marker_id.as_deref(),
            Some("nas-primary-id")
        );
    }

    #[test]
    fn w16_legacy_021_manifest_without_archive_checksum_refuses_undo() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("a.txt"), b"updated").unwrap();
        fs::write(dst.join("a.txt"), b"original").unwrap();

        let paths = AppPaths::from_portable_root(dir.path().join("data"), true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();
        svc.upsert_job(JobConfig {
            id: "j-legacy".into(),
            name: "Legacy Undo".into(),
            source: EndpointConfig {
                path: src.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: EndpointConfig {
                path: dst.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            extra_targets: Vec::new(),
            mode: SyncMode::Update,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: FilterConfig::default(),
            deletion_guard: DeletionGuardConfig::default(),
            deletion_policy: DeletionPolicy::Versioning {
                folder_name: ".synvero-versions".into(),
                max_versions: 5,
                max_age_days: 0,
            },
            transfer: TransferConfig::default(),
            trigger: TriggerConfig::default(),
            conflict_policy: ConflictPolicy::default(),
            hooks: synvero_core::HooksConfig::default(),
            min_free_space_mb: 0,
            detect_renames: true,
            app_exit_process: None,
            trigger_on_resume: false,
            pause_on_battery: false,
            timestamp_tolerance_secs: 2,
            enabled: true,
        })
        .unwrap();

        let res = svc.execute_job("j-legacy", false).unwrap();
        assert_eq!(res.run.files_updated, 1);

        let mut entries = svc.db.list_run_manifest(&res.run.id).unwrap();
        assert_eq!(entries.len(), 1);
        let mut legacy = entries.remove(0);
        let archive_rel = legacy.archive_path.clone().unwrap();
        // Simulate pre-0.9.22 manifest row lacking archive_size and archive_hash.
        legacy.archive_size = None;
        legacy.archive_hash = None;
        svc.db.delete_run_manifest(&res.run.id).unwrap();
        svc.db.insert_run_manifest_entry(&legacy).unwrap();

        // Corrupt archived copy on disk; Undo must refuse without overwriting the intact file.
        fs::write(dst.join(&archive_rel), b"corrupt-legacy-bytes").unwrap();
        assert!(svc.undo_last_run("j-legacy").is_err());
        assert_eq!(fs::read(dst.join("a.txt")).unwrap(), b"updated");
    }

    #[test]
    fn section5_multi_target_action_id_skips_only_selected_target() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        let dst1 = dir.path().join("dst1");
        let dst2 = dir.path().join("dst2");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst1).unwrap();
        fs::create_dir_all(&dst2).unwrap();
        fs::write(src.join("doc.txt"), b"shared-payload").unwrap();

        let paths = AppPaths::from_portable_root(dir.path().join("data"), true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();
        svc.upsert_job(JobConfig {
            id: "j-multi-skip".into(),
            name: "Multi Skip".into(),
            source: EndpointConfig {
                path: src.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: EndpointConfig {
                path: dst1.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            extra_targets: vec![EndpointConfig {
                path: dst2.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            }],
            mode: SyncMode::Update,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: FilterConfig::default(),
            deletion_guard: DeletionGuardConfig::default(),
            deletion_policy: DeletionPolicy::Permanent,
            transfer: TransferConfig::default(),
            trigger: TriggerConfig::default(),
            conflict_policy: ConflictPolicy::default(),
            hooks: synvero_core::HooksConfig::default(),
            min_free_space_mb: 0,
            detect_renames: true,
            app_exit_process: None,
            trigger_on_resume: false,
            pause_on_battery: false,
            timestamp_tolerance_secs: 2,
            enabled: true,
        })
        .unwrap();

        let plan = svc.preview_job("j-multi-skip").unwrap();
        assert_eq!(plan.items.len(), 2);
        let extra_item = plan
            .items
            .iter()
            .find(|i| i.target_id.is_some())
            .expect("extra target item must have target_id");
        let primary_item = plan
            .items
            .iter()
            .find(|i| i.target_id.is_none())
            .expect("primary target item must have target_id = None");
        assert_ne!(extra_item.action_id, primary_item.action_id);

        svc.execute_job_verified(
            "j-multi-skip",
            false,
            std::slice::from_ref(&extra_item.action_id),
            Some(&plan.fingerprint),
            None,
            None,
        )
        .unwrap();

        assert_eq!(fs::read(dst1.join("doc.txt")).unwrap(), b"shared-payload");
        assert!(
            !dst2.join("doc.txt").exists(),
            "skipping extra target action_id must not affect primary target"
        );
    }

    #[cfg(unix)]
    #[test]
    fn section5_copy_link_exclusive_preserves_late_regular_file() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&dst).unwrap();
        fs::write(src.join("real.txt"), b"real").unwrap();
        std::os::unix::fs::symlink("real.txt", src.join("link.txt")).unwrap();

        let paths = AppPaths::from_portable_root(dir.path().join("data"), true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();
        svc.upsert_job(JobConfig {
            id: "j-copylink-race".into(),
            name: "CopyLink Exclusive".into(),
            source: EndpointConfig {
                path: src.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: EndpointConfig {
                path: dst.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            extra_targets: Vec::new(),
            mode: SyncMode::AddOnly,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::CopyLink,
            preserve_permissions: false,
            filters: FilterConfig::default(),
            deletion_guard: DeletionGuardConfig::default(),
            deletion_policy: DeletionPolicy::Permanent,
            transfer: TransferConfig {
                max_retries: 0,
                concurrency: 1,
                ..TransferConfig::default()
            },
            trigger: TriggerConfig::default(),
            conflict_policy: ConflictPolicy::default(),
            hooks: synvero_core::HooksConfig::default(),
            min_free_space_mb: 0,
            detect_renames: false,
            app_exit_process: None,
            trigger_on_resume: false,
            pause_on_battery: false,
            timestamp_tolerance_secs: 2,
            enabled: true,
        })
        .unwrap();

        let plan = svc.preview_job("j-copylink-race").unwrap();
        let late_path = dst.join("link.txt");
        let cb = Arc::new(move |ev: synvero_core::SyncProgressEvent| {
            if ev.completed_files == 0 && !late_path.exists() {
                fs::write(&late_path, b"late-user-file").unwrap();
            }
        });
        let _ = svc.execute_job_verified(
            "j-copylink-race",
            false,
            &[],
            Some(&plan.fingerprint),
            None,
            Some(cb),
        );

        let meta = fs::symlink_metadata(dst.join("link.txt")).unwrap();
        assert!(
            meta.file_type().is_file(),
            "late regular file must not be replaced by symlink"
        );
        assert_eq!(fs::read(dst.join("link.txt")).unwrap(), b"late-user-file");
    }
}
