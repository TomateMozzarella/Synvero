use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use synvero_core::{
    AppInfo, AppPreferences, DiagnosticsSummary, ExecutionResult, JobConfig, JobOverview,
    RunRecord, RuntimeJobPhase, RuntimeJobSnapshot, SyncPlan, TriggerConfig,
};
use synvero_state::{collect_diagnostics, AppPaths, ConfigStore, StateDb};
use synvero_storage::{Endpoint, LocalEndpoint, TargetMarker};
use uuid::Uuid;

use crate::executor::{plan_with_endpoints, EngineError};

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

    fn lock_for_target(&self, target_path: &str) -> Arc<Mutex<()>> {
        let key = target_path.trim().to_ascii_lowercase();
        let mut map = self.target_locks.lock().unwrap();
        Arc::clone(map.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))))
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
        let mut cfg = self.config_store.load()?;
        cfg.preferences = prefs;
        self.config_store.save(&cfg)?;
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

        let source_ep = LocalEndpoint::new(&job.source.path);
        let target_ep = LocalEndpoint::new(&job.target.path);

        if !source_ep
            .probe(
                job.source.expected_marker_id.as_deref(),
                job.source.require_marker,
            )
            .is_ready()
        {
            return Err(EngineError::EndpointUnavailable {
                side: "source",
                reason: "Source endpoint is unavailable".into(),
            });
        }
        if !target_ep
            .probe(
                job.target.expected_marker_id.as_deref(),
                job.target.require_marker,
            )
            .is_ready()
        {
            return Err(EngineError::EndpointUnavailable {
                side: "target",
                reason: "Target endpoint is unavailable".into(),
            });
        }

        let now_ms = chrono::Utc::now().timestamp_millis();
        let rel = &conflict.relative_path;

        match resolution {
            synvero_core::ConflictResolution::KeepSource => {
                if conflict.source_size.is_some() {
                    target_ep.archive_before_overwrite(rel, &job.deletion_policy)?;
                    let (bytes, modified_ms, hash) =
                        crate::executor::copy_between(&source_ep, &target_ep, rel, None)?;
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
                } else {
                    target_ep.delete_with_policy(rel, &job.deletion_policy)?;
                    self.db.delete_baseline_entry(&job.id, rel)?;
                }
            }
            synvero_core::ConflictResolution::KeepTarget => {
                if conflict.target_size.is_some() {
                    source_ep.archive_before_overwrite(rel, &job.deletion_policy)?;
                    let (bytes, modified_ms, hash) =
                        crate::executor::copy_between(&target_ep, &source_ep, rel, None)?;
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
                } else {
                    source_ep.delete_with_policy(rel, &job.deletion_policy)?;
                    self.db.delete_baseline_entry(&job.id, rel)?;
                }
            }
            synvero_core::ConflictResolution::KeepBoth => {
                match (conflict.source_size.is_some(), conflict.target_size.is_some()) {
                    (true, true) => {
                        let copy_path = crate::executor::conflict_copy_path(rel);
                        let (t_bytes, t_mtime, t_hash) = crate::executor::copy_between_to_path(
                            &target_ep,
                            &source_ep,
                            rel,
                            &copy_path,
                            None,
                        )?;
                        let _ = crate::executor::copy_between_to_path(
                            &target_ep,
                            &target_ep,
                            rel,
                            &copy_path,
                            None,
                        )?;
                        let (s_bytes, s_mtime, s_hash) =
                            crate::executor::copy_between(&source_ep, &target_ep, rel, None)?;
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
                            crate::executor::copy_between(&source_ep, &target_ep, rel, None)?;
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
                            crate::executor::copy_between(&target_ep, &source_ep, rel, None)?;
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
    }

    pub fn upsert_job(&self, mut job: JobConfig) -> Result<JobConfig, EngineError> {
        if job.id.trim().is_empty() {
            job.id = Uuid::new_v4().to_string();
        }
        let mut cfg = self.config_store.load()?;
        let mut reset_baseline = false;
        if let Some(existing) = cfg.jobs.iter_mut().find(|j| j.id == job.id) {
            if existing.source.path != job.source.path
                || existing.target.path != job.target.path
                || existing.source.expected_marker_id != job.source.expected_marker_id
                || existing.target.expected_marker_id != job.target.expected_marker_id
            {
                reset_baseline = true;
            }
            *existing = job.clone();
        } else {
            cfg.jobs.push(job.clone());
        }
        self.config_store.save(&cfg)?;
        if reset_baseline {
            self.db.clear_job_baseline(&job.id)?;
        }
        Ok(job)
    }

    pub fn delete_job(&self, job_id: &str) -> Result<(), EngineError> {
        let mut cfg = self.config_store.load()?;
        let before = cfg.jobs.len();
        cfg.jobs.retain(|j| j.id != job_id);
        if cfg.jobs.len() == before {
            return Err(EngineError::JobNotFound(job_id.to_string()));
        }
        self.config_store.save(&cfg)?;
        self.db.clear_job_baseline(job_id)?;
        Ok(())
    }

    pub fn init_target_marker(
        &self,
        target_path: &str,
        marker_id: Option<&str>,
    ) -> Result<TargetMarker, EngineError> {
        let id = marker_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let ep = crate::open_endpoint_resolved(target_path, synvero_core::SymlinkPolicy::Ignore)?;
        Ok(ep.init_marker(&id)?)
    }

    pub fn preview_job(&self, job_id: &str) -> Result<SyncPlan, EngineError> {
        let job = self.find_job(job_id)?;
        let source_ep = crate::open_endpoint_resolved(&job.source.path, job.symlink_policy)?;
        let target_ep = crate::open_endpoint_resolved(&job.target.path, job.symlink_policy)?;
        plan_with_endpoints(&job, source_ep.as_ref(), target_ep.as_ref(), &self.db)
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
        let target_lock = self.lock_for_target(&job.target.path);
        let _guard = target_lock.lock().unwrap();

        let source_ep = crate::open_endpoint_resolved(&job.source.path, job.symlink_policy)?;
        let target_ep = crate::open_endpoint_resolved(&job.target.path, job.symlink_policy)?;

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
            expected_plan_fingerprint,
            cancel_flag.clone(),
            on_progress.clone(),
        );

        // Multi-target fan-out: extra targets never inherit a primary-target deletion-guard override.
        if let Ok(primary_exec) = &mut result {
            for extra in &job.extra_targets {
                if extra.path.trim().is_empty() {
                    continue;
                }
                let extra_lock = self.lock_for_target(&extra.path);
                let _extra_guard = extra_lock.lock().unwrap();
                let Ok(extra_ep) = crate::open_endpoint_resolved(&extra.path, job.symlink_policy)
                else {
                    continue;
                };
                let mut extra_job = job.clone();
                extra_job.id = format!("{}::extra::{}", job.id, extra.path);
                extra_job.target = extra.clone();
                match crate::executor::execute_with_endpoints_filtered(
                    &extra_job,
                    source_ep.as_ref(),
                    extra_ep.as_ref(),
                    &self.db,
                    false,
                    skip_paths,
                    cancel_flag.clone(),
                    None,
                ) {
                    Ok(extra_exec) => {
                        primary_exec.run.files_copied += extra_exec.run.files_copied;
                        primary_exec.run.files_updated += extra_exec.run.files_updated;
                        primary_exec.run.files_deleted += extra_exec.run.files_deleted;
                        primary_exec.run.bytes_transferred += extra_exec.run.bytes_transferred;
                        primary_exec.run.error_count += extra_exec.run.error_count;
                        primary_exec.errors.extend(extra_exec.errors);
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
        }

        match &result {
            Ok(exec) if exec.errors.is_empty() => {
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
    }

    /// 1-Click Undo: restores files archived into `.synvero-versions/` during the job's most recent run.
    pub fn undo_last_run(&self, job_id: &str) -> Result<u32, EngineError> {
        let job = self.find_job(job_id)?;
        let runs = self.db.list_runs(Some(job_id), 1)?;
        let Some(last_run) = runs.first() else {
            return Ok(0);
        };
        let folder = match &job.deletion_policy {
            synvero_core::DeletionPolicy::Versioning { folder_name, .. }
            | synvero_core::DeletionPolicy::StaggeredVersioning { folder_name, .. } => {
                folder_name.as_str()
            }
            _ => synvero_core::DEFAULT_VERSIONS_DIR,
        };
        let versions = crate::browser::list_archived_versions(&job.target.path, folder);
        let window_start = last_run.started_at_ms - 5_000;
        let window_end = last_run.finished_at_ms + 5_000;

        let mut restored = 0u32;
        let mut seen = std::collections::HashSet::new();
        for entry in versions {
            if entry.archived_at_ms >= window_start
                && entry.archived_at_ms <= window_end
                && seen.insert(entry.relative_path.clone())
                && crate::browser::restore_archived_version(
                    &job.target.path,
                    folder,
                    &entry.archived_relative_path,
                    &entry.relative_path,
                )
                .is_ok()
            {
                restored += 1;
            }
        }
        Ok(restored)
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
        let folder = match &job.deletion_policy {
            synvero_core::DeletionPolicy::Versioning { folder_name, .. }
            | synvero_core::DeletionPolicy::StaggeredVersioning { folder_name, .. } => {
                folder_name.as_str()
            }
            _ => synvero_core::DEFAULT_VERSIONS_DIR,
        };
        Ok(crate::browser::list_archived_versions(&job.target.path, folder))
    }

    pub fn restore_archived_version(
        &self,
        job_id: &str,
        archived_relative_path: &str,
        original_relative_path: &str,
    ) -> Result<(), EngineError> {
        let job = self.find_job(job_id)?;
        let folder = match &job.deletion_policy {
            synvero_core::DeletionPolicy::Versioning { folder_name, .. }
            | synvero_core::DeletionPolicy::StaggeredVersioning { folder_name, .. } => {
                folder_name.as_str()
            }
            _ => synvero_core::DEFAULT_VERSIONS_DIR,
        };
        crate::browser::restore_archived_version(
            &job.target.path,
            folder,
            archived_relative_path,
            original_relative_path,
        )
        .map_err(|msg| EngineError::EndpointUnavailable {
            side: "target",
            reason: msg,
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
        scope: synvero_core::ConfigExportScope,
        password: Option<&str>,
    ) -> Result<usize, EngineError> {
        let decrypted;
        let toml_text = if crate::backup_crypto::is_encrypted_backup(raw_input) {
            decrypted = crate::backup_crypto::decrypt_backup(raw_input, password.unwrap_or(""))?;
            decrypted.as_str()
        } else {
            raw_input
        };

        let mut parsed: synvero_state::AppConfig =
            toml::from_str(toml_text).map_err(synvero_state::ConfigError::Parse)?;
        parsed.validate()?;

        // P0-07: Sanitize imported jobs — never auto-enable background execution or run
        // arbitrary shell hooks from an imported configuration file.
        for job in &mut parsed.jobs {
            job.enabled = false;
            job.hooks.pre_sync_command = None;
            job.hooks.post_sync_command = None;
            job.hooks.on_error_command = None;
        }

        let mut current = self.config_store.load()?;
        let previous_endpoints: HashMap<String, (String, String, Option<String>, Option<String>)> =
            current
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

        let mut baselines_to_clear = Vec::new();
        if matches!(
            scope,
            synvero_core::ConfigExportScope::All | synvero_core::ConfigExportScope::JobsOnly
        ) {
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
                    baselines_to_clear.push(job.id.clone());
                }
            }
        }

        match scope {
            synvero_core::ConfigExportScope::All => {
                current = parsed;
            }
            synvero_core::ConfigExportScope::JobsOnly => {
                current.jobs = parsed.jobs;
            }
            synvero_core::ConfigExportScope::PreferencesOnly => {
                current.preferences = parsed.preferences;
            }
        }
        let count = current.jobs.len();
        self.config_store.save(&current)?;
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
}
