use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use synvero_core::{AppPreferences, JobConfig};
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
pub struct AppConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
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
            preferences: AppPreferences::default(),
            jobs: Vec::new(),
        }
    }
}

impl AppConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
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
}

impl ConfigStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<AppConfig, ConfigError> {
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

    /// Validates and atomically replaces the config file (write temp -> sync -> rename).
    pub fn save(&self, config: &AppConfig) -> Result<(), ConfigError> {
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
            match fs::rename(&temp_path, &self.path) {
                Ok(()) => Ok(()),
                #[cfg(windows)]
                Err(_) if self.path.exists() => {
                    fs::remove_file(&self.path)?;
                    fs::rename(&temp_path, &self.path)
                }
                Err(err) => Err(err),
            }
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
}
