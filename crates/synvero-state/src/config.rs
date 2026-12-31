use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use synvero_core::{expand_path_macros, AppPreferences, ConfigExportScope, DeletionPolicy, JobConfig};
use thiserror::Error;
use uuid::Uuid;

pub const CONFIG_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config I/O error at '{path}': {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid config TOML: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("failed to serialize config TOML: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("config validation failed: {0}")]
    Validation(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// P1-15: Present on exported config bundles so imports never silently wipe omitted sections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_scope: Option<ConfigExportScope>,
    #[serde(default)]
    pub preferences: AppPreferences,
    #[serde(default)]
    pub jobs: Vec<JobConfig>,
}

fn default_schema_version() -> u32 {
    CONFIG_SCHEMA_VERSION
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            export_scope: None,
            preferences: AppPreferences::default(),
            jobs: Vec::new(),
        }
    }
}

fn normalize_comparable_endpoint(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains("://") {
        return trimmed.trim_end_matches('/').to_ascii_lowercase();
    }
    let expanded = expand_path_macros(trimmed);
    let path = PathBuf::from(&expanded);
    let resolved = fs::canonicalize(&path).unwrap_or(path);
    let s = resolved.to_string_lossy().replace('\\', "/");
    let stripped = s.strip_prefix("//?/").unwrap_or(&s);
    let trimmed_slash = stripped.trim_end_matches('/');
    if cfg!(windows) {
        trimmed_slash.to_ascii_lowercase()
    } else {
        trimmed_slash.to_string()
    }
}

fn paths_overlap(a: &str, b: &str) -> bool {
    let na = normalize_comparable_endpoint(a);
    let nb = normalize_comparable_endpoint(b);
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb {
        return true;
    }
    // Check parent/child containment on directory boundary
    let a_prefix = format!("{na}/");
    let b_prefix = format!("{nb}/");
    nb.starts_with(&a_prefix) || na.starts_with(&b_prefix)
}

fn validate_versions_folder_name(folder_name: &str, job_name: &str) -> Result<(), ConfigError> {
    let trimmed = folder_name.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains(':') {
        return Err(ConfigError::Validation(format!(
            "job '{job_name}' versions folder '{trimmed}' must be a single relative directory name"
        )));
    }
    let mut comps = Path::new(trimmed).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err(ConfigError::Validation(format!(
            "job '{job_name}' versions folder '{trimmed}' is not a safe directory name"
        ))),
    }
}

impl AppConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        // P1-15: Reject incompatible future/invalid schema versions.
        if self.schema_version == 0 || self.schema_version > CONFIG_SCHEMA_VERSION {
            return Err(ConfigError::Validation(format!(
                "unsupported config schema_version {} (supported: 1..={CONFIG_SCHEMA_VERSION})",
                self.schema_version
            )));
        }

        let mut ids = HashSet::new();
        for job in &self.jobs {
            if job.id.trim().is_empty() {
                return Err(ConfigError::Validation("job id must not be empty".into()));
            }
            if !ids.insert(job.id.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "duplicate job id '{}'",
                    job.id
                )));
            }
            if job.name.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "job '{}' name must not be empty",
                    job.id
                )));
            }
            if job.source.path.trim().is_empty() || job.target.path.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "job '{}' must have non-empty source and target paths",
                    job.name
                )));
            }
            // R12: Multi-target fan-out is only valid for forward-only modes.
            let has_extra = job.extra_targets.iter().any(|et| !et.path.trim().is_empty());
            if has_extra
                && !matches!(
                    job.mode,
                    synvero_core::SyncMode::Update
                        | synvero_core::SyncMode::Mirror
                        | synvero_core::SyncMode::AddOnly
                )
            {
                return Err(ConfigError::Validation(format!(
                    "job '{}' cannot use extra_targets with {:?} mode (only Update, Mirror, and AddOnly support multi-target fan-out)",
                    job.name, job.mode
                )));
            }
            // P1-02: Prevent identical or nested source/target/extra_target roots (infinite recursion).
            if paths_overlap(&job.source.path, &job.target.path) {
                return Err(ConfigError::Validation(format!(
                    "job '{}' source and target paths must not be identical or nested inside each other",
                    job.name
                )));
            }
            for (idx, extra) in job.extra_targets.iter().enumerate() {
                if extra.path.trim().is_empty() {
                    continue;
                }
                if paths_overlap(&job.source.path, &extra.path)
                    || paths_overlap(&job.target.path, &extra.path)
                {
                    return Err(ConfigError::Validation(format!(
                        "job '{}' extra target '{}' overlaps with source or primary target",
                        job.name, extra.path
                    )));
                }
                for other in job.extra_targets.iter().skip(idx + 1) {
                    if !other.path.trim().is_empty() && paths_overlap(&extra.path, &other.path) {
                        return Err(ConfigError::Validation(format!(
                            "job '{}' has overlapping extra targets '{}' and '{}'",
                            job.name, extra.path, other.path
                        )));
                    }
                }
            }
            // P1-02: Ensure versioning folder name cannot escape endpoint root.
            match &job.deletion_policy {
                DeletionPolicy::Versioning { folder_name, .. }
                | DeletionPolicy::StaggeredVersioning { folder_name, .. } => {
                    validate_versions_folder_name(folder_name, &job.name)?;
                }
                _ => {}
            }
            if job.deletion_guard.max_delete_percent > 100 {
                return Err(ConfigError::Validation(format!(
                    "job '{}' deletion guard percent must be <= 100",
                    job.name
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct ConfigStore {
    path: PathBuf,
    in_process_lock: Arc<Mutex<()>>,
}

impl ConfigStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            in_process_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn acquire_file_lock(&self) -> Result<LockFileGuard, ConfigError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
                path: parent.display().to_string(),
                source,
            })?;
        }
        let lock_path = self.path.with_extension("toml.lock");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock_path)
            {
                Ok(mut f) => {
                    let _ = write!(f, "{}", std::process::id());
                    return Ok(LockFileGuard { path: lock_path });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    // Clean up stale lock files older than 30 seconds (e.g. crashed process).
                    if let Ok(meta) = fs::metadata(&lock_path) {
                        if let Ok(mtime) = meta.modified() {
                            if std::time::SystemTime::now()
                                .duration_since(mtime)
                                .is_ok_and(|age| age > Duration::from_secs(30))
                            {
                                let _ = fs::remove_file(&lock_path);
                                continue;
                            }
                        }
                    }
                    if Instant::now() >= deadline {
                        return Err(ConfigError::Io {
                            path: lock_path.display().to_string(),
                            source: std::io::Error::new(
                                std::io::ErrorKind::TimedOut,
                                "timed out waiting for config lock",
                            ),
                        });
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(source) => {
                    return Err(ConfigError::Io {
                        path: lock_path.display().to_string(),
                        source,
                    });
                }
            }
        }
    }

    /// P1-23: Runs a read-modify-write transaction under both an in-process mutex and a
    /// cross-process lock file so concurrent saves from UI, daemon, or CLI never lose updates.
    pub fn mutate<F, R>(&self, f: F) -> Result<R, ConfigError>
    where
        F: FnOnce(&mut AppConfig) -> Result<R, ConfigError>,
    {
        let _mem_guard = self.in_process_lock.lock().unwrap();
        let _file_guard = self.acquire_file_lock()?;
        let mut cfg = self.load_unlocked()?;
        let out = f(&mut cfg)?;
        self.save_unlocked(&cfg)?;
        Ok(out)
    }

    pub fn load(&self) -> Result<AppConfig, ConfigError> {
        let _mem_guard = self.in_process_lock.lock().unwrap();
        self.load_unlocked()
    }

    fn load_unlocked(&self) -> Result<AppConfig, ConfigError> {
        if !self.path.exists() {
            return Ok(AppConfig::default());
        }
        let raw = fs::read_to_string(&self.path).map_err(|source| ConfigError::Io {
            path: self.path.display().to_string(),
            source,
        })?;
        let cfg: AppConfig = toml::from_str(&raw)?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validates and atomically replaces the config file (write temp -> sync -> atomic replace).
    pub fn save(&self, config: &AppConfig) -> Result<(), ConfigError> {
        let _mem_guard = self.in_process_lock.lock().unwrap();
        let _file_guard = self.acquire_file_lock()?;
        self.save_unlocked(config)
    }

    fn save_unlocked(&self, config: &AppConfig) -> Result<(), ConfigError> {
        config.validate()?;
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
                path: parent.display().to_string(),
                source,
            })?;
        }

        let content = toml::to_string_pretty(config)?;
        let temp_path = self.path.with_extension(format!("toml.tmp.{}", Uuid::new_v4()));

        let res = (|| -> std::io::Result<()> {
            let mut f = File::create(&temp_path)?;
            f.write_all(content.as_bytes())?;
            f.sync_all()?;
            drop(f);
            atomic_replace_config(&temp_path, &self.path)
        })();

        if let Err(source) = res {
            let _ = fs::remove_file(&temp_path);
            return Err(ConfigError::Io {
                path: self.path.display().to_string(),
                source,
            });
        }

        Ok(())
    }
}

struct LockFileGuard {
    path: PathBuf,
}

impl Drop for LockFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(not(windows))]
fn atomic_replace_config(temp_path: &Path, target_path: &Path) -> std::io::Result<()> {
    fs::rename(temp_path, target_path)
}

#[cfg(windows)]
fn atomic_replace_config(temp_path: &Path, target_path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(
            lpExistingFileName: *const u16,
            lpNewFileName: *const u16,
            dwFlags: u32,
        ) -> i32;
    }
    let from_w: Vec<u16> = temp_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let to_w: Vec<u16> = target_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let ok = unsafe {
        MoveFileExW(
            from_w.as_ptr(),
            to_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synvero_core::{
        CompareMethod, DeletionGuardConfig, EndpointConfig, FilterConfig, LanguagePreference,
        SyncMode, ThemePreference,
    };
    use tempfile::tempdir;

    #[test]
    fn saves_and_loads_config_atomically() {
        let dir = tempdir().unwrap();
        let store = ConfigStore::new(dir.path().join("config.toml"));
        assert!(store.load().unwrap().jobs.is_empty());

        let mut cfg = AppConfig::default();
        cfg.preferences.language = LanguagePreference::De;
        cfg.preferences.theme = ThemePreference::Dark;
        cfg.jobs.push(JobConfig {
            id: "j1".into(),
            name: "Documents".into(),
            source: EndpointConfig {
                path: r"C:\Users\demo\Documents".into(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: EndpointConfig {
                path: r"\\NAS\backup\Documents".into(),
                expected_marker_id: Some("nas-docs".into()),
                require_marker: true,
            },
            extra_targets: Vec::new(),
            mode: SyncMode::Update,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: FilterConfig::default(),
            deletion_guard: DeletionGuardConfig::default(),
            deletion_policy: synvero_core::DeletionPolicy::default(),
            transfer: synvero_core::TransferConfig::default(),
            trigger: synvero_core::TriggerConfig::default(),
            conflict_policy: synvero_core::ConflictPolicy::default(),
            hooks: synvero_core::HooksConfig::default(),
            min_free_space_mb: 100,
            detect_renames: true,
            app_exit_process: None,
            trigger_on_resume: false,
            pause_on_battery: false,
            timestamp_tolerance_secs: 2,
            enabled: true,
        });

        store.save(&cfg).unwrap();
        let loaded = store.load().unwrap();
        assert_eq!(loaded.preferences.language, LanguagePreference::De);
        assert_eq!(loaded.jobs.len(), 1);
        assert_eq!(loaded.jobs[0].name, "Documents");
    }

    #[test]
    fn p1_02_rejects_overlapping_roots_and_unsafe_version_folder() {
        let mut cfg = AppConfig::default();
        let mut job = JobConfig {
            id: "j-overlap".into(),
            name: "Overlap".into(),
            source: EndpointConfig {
                path: "/data/work".into(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: EndpointConfig {
                path: "/data/work/backup".into(),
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
        cfg.jobs.push(job.clone());
        assert!(cfg.validate().is_err(), "nested source/target must be rejected");

        job.target.path = "/data/backup".into();
        job.deletion_policy = synvero_core::DeletionPolicy::Versioning {
            folder_name: "../escape".into(),
            max_versions: 3,
            max_age_days: 0,
        };
        cfg.jobs[0] = job;
        assert!(cfg.validate().is_err(), "traversal version folder must be rejected");
    }

    #[test]
    fn p1_15_rejects_unsupported_schema_version() {
        let mut cfg = AppConfig {
            schema_version: CONFIG_SCHEMA_VERSION + 99,
            ..Default::default()
        };
        assert!(cfg.validate().is_err());

        cfg.schema_version = 0;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn p1_23_concurrent_mutate_serializes_without_lost_updates() {
        let dir = tempdir().unwrap();
        let store = std::sync::Arc::new(ConfigStore::new(dir.path().join("config.toml")));
        let mut handles = Vec::new();
        for i in 0..8usize {
            let s = store.clone();
            handles.push(std::thread::spawn(move || {
                s.mutate(|cfg| {
                    cfg.jobs.push(JobConfig {
                        id: format!("job-{i}"),
                        name: format!("Job {i}"),
                        source: EndpointConfig {
                            path: format!("/src/{i}"),
                            expected_marker_id: None,
                            require_marker: false,
                        },
                        target: EndpointConfig {
                            path: format!("/dst/{i}"),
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
                    });
                    Ok(())
                })
                .unwrap();
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let loaded = store.load().unwrap();
        assert_eq!(loaded.jobs.len(), 8, "all 8 concurrent mutations must survive");
    }
}
