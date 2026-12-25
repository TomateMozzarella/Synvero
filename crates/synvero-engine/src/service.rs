use synvero_core::{
    AppInfo, AppPreferences, DiagnosticsSummary, ExecutionResult, JobConfig, JobOverview,
    RunRecord, RuntimeJobPhase, RuntimeJobSnapshot, SyncPlan, TriggerConfig,
};
use synvero_state::{collect_diagnostics, AppPaths, ConfigStore, StateDb};
use synvero_storage::{Endpoint, LocalEndpoint, TargetMarker};
use uuid::Uuid;

use crate::executor::{execute_with_endpoints, plan_with_endpoints, EngineError};

pub struct SynveroService {
    paths: AppPaths,
    config_store: ConfigStore,
    db: StateDb,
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
        })
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn app_info(&self) -> AppInfo {
        AppInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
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
        Ok(self.config_store.load()?.preferences)
    }

    pub fn update_preferences(&self, prefs: AppPreferences) -> Result<AppPreferences, EngineError> {
        let mut cfg = self.config_store.load()?;
        cfg.preferences = prefs.clone();
        self.config_store.save(&cfg)?;
        Ok(prefs)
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
            let source_ep = LocalEndpoint::new(&job.source.path);
            let target_ep = LocalEndpoint::new(&job.target.path);
            let source_probe = source_ep.probe(
                job.source.expected_marker_id.as_deref(),
                job.source.require_marker,
            );
            let target_probe = target_ep.probe(
                job.target.expected_marker_id.as_deref(),
                job.target.require_marker,
            );
            let last_run = self.db.last_run_for_job(&job.id)?;
            let runtime = runtime_lookup(&job);
            overviews.push(JobOverview {
                job,
                source_probe,
                target_probe,
                last_run,
                runtime,
            });
        }

        Ok(overviews)
    }

    pub fn upsert_job(&self, mut job: JobConfig) -> Result<JobConfig, EngineError> {
        if job.id.trim().is_empty() {
            job.id = Uuid::new_v4().to_string();
        }
        let mut cfg = self.config_store.load()?;
        if let Some(existing) = cfg.jobs.iter_mut().find(|j| j.id == job.id) {
            *existing = job.clone();
        } else {
            cfg.jobs.push(job.clone());
        }
        self.config_store.save(&cfg)?;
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
        let ep = LocalEndpoint::new(target_path);
        Ok(ep.init_marker(&id)?)
    }

    pub fn preview_job(&self, job_id: &str) -> Result<SyncPlan, EngineError> {
        let job = self.find_job(job_id)?;
        let source_ep = LocalEndpoint::new(&job.source.path);
        let target_ep = LocalEndpoint::new(&job.target.path);
        plan_with_endpoints(&job, &source_ep, &target_ep, &self.db)
    }

    pub fn execute_job(
        &self,
        job_id: &str,
        allow_guarded_deletions: bool,
    ) -> Result<ExecutionResult, EngineError> {
        let job = self.find_job(job_id)?;
        let source_ep = LocalEndpoint::new(&job.source.path);
        let target_ep = LocalEndpoint::new(&job.target.path);
        execute_with_endpoints(
            &job,
            &source_ep,
            &target_ep,
            &self.db,
            allow_guarded_deletions,
        )
    }

    pub fn list_runs(&self, job_id: Option<&str>, limit: usize) -> Result<Vec<RunRecord>, EngineError> {
        Ok(self.db.list_runs(job_id, limit)?)
    }

    pub fn export_config_toml(&self) -> Result<String, EngineError> {
        let cfg = self.config_store.load()?;
        Ok(toml::to_string_pretty(&cfg).map_err(synvero_state::ConfigError::Serialize)?)
    }

    pub fn import_config_toml(&self, raw_toml: &str) -> Result<usize, EngineError> {
        let parsed: synvero_state::AppConfig =
            toml::from_str(raw_toml).map_err(synvero_state::ConfigError::Parse)?;
        parsed.validate()?;
        let count = parsed.jobs.len();
        self.config_store.save(&parsed)?;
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
        CompareMethod, DeletionGuardConfig, DeletionPolicy, EndpointConfig, FilterConfig, SyncMode,
        TransferConfig,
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
                mode: SyncMode::Mirror,
                compare_method: CompareMethod::ContentHash,
                filters: FilterConfig::default(),
                deletion_guard: DeletionGuardConfig::default(),
                deletion_policy: DeletionPolicy::default(),
                transfer: TransferConfig::default(),
                trigger: TriggerConfig::default(),
                timestamp_tolerance_secs: 2,
                enabled: true,
            })
            .unwrap();

        let plan = svc.preview_job(&job.id).unwrap();
        assert_eq!(plan.summary.files_to_copy, 1);

        let result = svc.execute_job(&job.id, false).unwrap();
        assert_eq!(result.run.files_copied, 1);
        assert_eq!(fs::read(dst_dir.join("notes.txt")).unwrap(), b"v1");

        // Export & re-import config roundtrip
        let exported = svc.export_config_toml().unwrap();
        assert_eq!(svc.import_config_toml(&exported).unwrap(), 1);

        // Second preview should find 0 changes.
        let plan_after = svc.preview_job(&job.id).unwrap();
        assert_eq!(plan_after.summary.total_actions, 0);
        assert_eq!(plan_after.summary.unchanged_files, 1);
    }
}
