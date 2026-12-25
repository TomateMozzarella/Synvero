use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use thiserror::Error;

pub const PORTABLE_MARKER_FILE: &str = "portable.mode";

#[derive(Debug, Error)]
pub enum PathsError {
    #[error("could not determine standard application directories")]
    NoStandardDirs,
    #[error("failed to create directory '{path}': {source}")]
    CreateDir {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub portable_mode: bool,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub logs_dir: PathBuf,
}

impl AppPaths {
    /// Resolves application paths:
    /// 1. `SYNVERO_DATA_DIR` env override (if set, behaves like portable isolated dir).
    /// 2. `portable.mode` next to the running executable -> `<exe_dir>/data/`.
    /// 3. Standard OS directories (`%APPDATA%\Synvero` + `%LOCALAPPDATA%\Synvero` on Windows, XDG on Linux).
    pub fn resolve() -> Result<Self, PathsError> {
        if let Ok(override_dir) = env::var("SYNVERO_DATA_DIR") {
            if !override_dir.trim().is_empty() {
                return Self::from_portable_root(PathBuf::from(override_dir), true);
            }
        }

        if let Ok(exe_path) = env::current_exe() {
            if let Some(exe_dir) = exe_path.parent() {
                if exe_dir.join(PORTABLE_MARKER_FILE).exists() {
                    return Self::from_portable_root(exe_dir.join("data"), true);
                }
            }
        }

        let proj = ProjectDirs::from("io", "synvero", "Synvero").ok_or(PathsError::NoStandardDirs)?;
        let config_dir = proj.config_dir().to_path_buf();
        let data_dir = proj.data_local_dir().to_path_buf();
        let logs_dir = data_dir.join("logs");

        let paths = Self {
            portable_mode: false,
            config_dir,
            data_dir,
            logs_dir,
        };
        paths.ensure_dirs()?;
        Ok(paths)
    }

    pub fn from_portable_root(root: impl AsRef<Path>, portable_mode: bool) -> Result<Self, PathsError> {
        let root = root.as_ref().to_path_buf();
        let paths = Self {
            portable_mode,
            config_dir: root.clone(),
            data_dir: root.clone(),
            logs_dir: root.join("logs"),
        };
        paths.ensure_dirs()?;
        Ok(paths)
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    pub fn db_file(&self) -> PathBuf {
        self.data_dir.join("state.db")
    }

    fn ensure_dirs(&self) -> Result<(), PathsError> {
        for dir in [&self.config_dir, &self.data_dir, &self.logs_dir] {
            fs::create_dir_all(dir).map_err(|source| PathsError::CreateDir {
                path: dir.display().to_string(),
                source,
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn portable_root_creates_expected_layout() {
        let dir = tempdir().unwrap();
        let paths = AppPaths::from_portable_root(dir.path().join("data"), true).unwrap();
        assert!(paths.portable_mode);
        assert!(paths.config_dir.exists());
        assert!(paths.logs_dir.exists());
        assert_eq!(paths.config_file(), dir.path().join("data").join("config.toml"));
        assert_eq!(paths.db_file(), dir.path().join("data").join("state.db"));
    }
}
