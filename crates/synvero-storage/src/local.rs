use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use synvero_core::{
    is_internal_artifact, normalize_relative_path, FileEntry, PathFilter, ProbeStatus,
    TARGET_MARKER_FILENAME, TEMP_FILE_PREFIX,
};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::endpoint::{Endpoint, StorageError, TargetMarker};

#[derive(Debug, Clone)]
pub struct LocalEndpoint {
    root: PathBuf,
}

impl LocalEndpoint {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: normalize_root_path(root.into()),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn resolve_relative(&self, relative_path: &str) -> Result<PathBuf, StorageError> {
        let normalized = normalize_relative_path(relative_path)?;
        let mut full = self.root.clone();
        for segment in normalized.split('/') {
            full.push(segment);
        }
        Ok(full)
    }

    fn read_marker(&self) -> Result<Option<TargetMarker>, StorageError> {
        let marker_path = self.root.join(TARGET_MARKER_FILENAME);
        if !marker_path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&marker_path).map_err(|source| StorageError::Io {
            path: marker_path.display().to_string(),
            source,
        })?;
        let marker: TargetMarker = serde_json::from_str(&raw)?;
        Ok(Some(marker))
    }
}

impl Endpoint for LocalEndpoint {
    fn probe(&self, expected_marker_id: Option<&str>, require_marker: bool) -> ProbeStatus {
        let meta = match fs::metadata(&self.root) {
            Ok(m) => m,
            Err(err) => {
                return ProbeStatus::TargetUnavailable {
                    reason: format!("Path '{}' is not accessible: {err}", self.root.display()),
                };
            }
        };

        if !meta.is_dir() {
            return ProbeStatus::TargetUnavailable {
                reason: format!("Path '{}' is not a directory", self.root.display()),
            };
        }

        // Verify directory can actually be listed (catches stale SMB/UNC mounts).
        if let Err(err) = fs::read_dir(&self.root) {
            return ProbeStatus::TargetUnavailable {
                reason: format!("Cannot read directory '{}': {err}", self.root.display()),
            };
        }

        let actual_marker = match self.read_marker() {
            Ok(m) => m.map(|item| item.marker_id),
            Err(err) => {
                return ProbeStatus::TargetUnavailable {
                    reason: format!("Failed to read target marker: {err}"),
                };
            }
        };

        if let Some(expected) = expected_marker_id {
            if actual_marker.as_deref() != Some(expected) {
                return ProbeStatus::TargetIdentityMismatch {
                    expected: expected.to_string(),
                    actual: actual_marker,
                };
            }
        } else if require_marker && actual_marker.is_none() {
            return ProbeStatus::TargetIdentityMismatch {
                expected: "<any initialized marker>".to_string(),
                actual: None,
            };
        }

        ProbeStatus::Ready {
            marker_id: actual_marker,
        }
    }

    fn init_marker(&self, marker_id: &str) -> Result<TargetMarker, StorageError> {
        fs::create_dir_all(&self.root).map_err(|source| StorageError::Io {
            path: self.root.display().to_string(),
            source,
        })?;

        let marker = TargetMarker {
            marker_id: marker_id.to_string(),
            created_at_ms: Utc::now().timestamp_millis(),
        };
        let payload = serde_json::to_vec_pretty(&marker)?;
        let marker_path = self.root.join(TARGET_MARKER_FILENAME);
        let temp_path = self
            .root
            .join(format!("{TEMP_FILE_PREFIX}marker.{}", Uuid::new_v4()));

        let write_result = (|| -> io::Result<()> {
            let mut f = File::create(&temp_path)?;
            f.write_all(&payload)?;
            f.sync_all()?;
            replace_file(&temp_path, &marker_path)?;
            Ok(())
        })();

        if let Err(source) = write_result {
            let _ = fs::remove_file(&temp_path);
            return Err(StorageError::Io {
                path: marker_path.display().to_string(),
                source,
            });
        }

        Ok(marker)
    }

    fn scan(
        &self,
        filter: &PathFilter,
        compute_hash: bool,
    ) -> Result<BTreeMap<String, FileEntry>, StorageError> {
        let mut entries = BTreeMap::new();

        for item in WalkDir::new(&self.root).follow_links(false) {
            let dent = item.map_err(|err| {
                let path = err
                    .path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| self.root.display().to_string());
                let io_err = err
                    .into_io_error()
                    .unwrap_or_else(|| io::Error::other("walkdir error"));
                StorageError::Io {
                    path,
                    source: io_err,
                }
            })?;

            if !dent.file_type().is_file() {
                continue;
            }

            let rel = match dent.path().strip_prefix(&self.root) {
                Ok(r) => r,
                Err(_) => continue,
            };

            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let normalized = normalize_relative_path(&rel_str)?;
            if is_internal_artifact(&normalized) || !filter.allows(&normalized) {
                continue;
            }

            let meta = dent.metadata().map_err(|err| {
                let io_err = err
                    .into_io_error()
                    .unwrap_or_else(|| io::Error::other("metadata error"));
                StorageError::Io {
                    path: dent.path().display().to_string(),
                    source: io_err,
                }
            })?;

            let modified_ms = system_time_to_ms(meta.modified().unwrap_or(UNIX_EPOCH));
            let hash = if compute_hash {
                Some(hash_file_blake3(dent.path())?)
            } else {
                None
            };

            entries.insert(
                normalized.clone(),
                FileEntry {
                    relative_path: normalized,
                    size: meta.len(),
                    modified_ms,
                    hash,
                },
            );
        }

        Ok(entries)
    }

    fn open_read(&self, relative_path: &str) -> Result<(Box<dyn Read + Send>, i64), StorageError> {
        let full = self.resolve_relative(relative_path)?;
        let file = File::open(&full).map_err(|source| StorageError::Io {
            path: full.display().to_string(),
            source,
        })?;
        let meta = file.metadata().map_err(|source| StorageError::Io {
            path: full.display().to_string(),
            source,
        })?;
        let modified_ms = system_time_to_ms(meta.modified().unwrap_or(UNIX_EPOCH));
        Ok((Box::new(BufReader::new(file)), modified_ms))
    }

    fn write_atomic(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
    ) -> Result<u64, StorageError> {
        let target_path = self.resolve_relative(relative_path)?;
        let parent = target_path.parent().unwrap_or(&self.root);
        fs::create_dir_all(parent).map_err(|source| StorageError::Io {
            path: parent.display().to_string(),
            source,
        })?;

        let temp_name = format!("{TEMP_FILE_PREFIX}{}", Uuid::new_v4());
        let temp_path = parent.join(temp_name);

        let copy_res = (|| -> io::Result<u64> {
            let file = File::create(&temp_path)?;
            let mut writer = BufWriter::new(file);
            let bytes = io::copy(reader, &mut writer)?;
            writer.flush()?;
            let inner = writer.into_inner().map_err(io::IntoInnerError::into_error)?;
            inner.sync_all()?;
            let _ = inner.set_modified(ms_to_system_time(modified_ms));
            drop(inner);

            replace_file(&temp_path, &target_path)?;
            Ok(bytes)
        })();

        match copy_res {
            Ok(bytes) => Ok(bytes),
            Err(source) => {
                let _ = fs::remove_file(&temp_path);
                Err(StorageError::Io {
                    path: target_path.display().to_string(),
                    source,
                })
            }
        }
    }

    fn delete_file(&self, relative_path: &str) -> Result<(), StorageError> {
        let target_path = self.resolve_relative(relative_path)?;
        match fs::remove_file(&target_path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(StorageError::Io {
                path: target_path.display().to_string(),
                source,
            }),
        }
    }
}

fn replace_file(temp_path: &Path, target_path: &Path) -> io::Result<()> {
    match fs::rename(temp_path, target_path) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(_) if target_path.exists() => {
            // Windows fs::rename can fail when destination exists and is read-only or locked briefly.
            fs::remove_file(target_path)?;
            fs::rename(temp_path, target_path)
        }
        Err(err) => Err(err),
    }
}

fn hash_file_blake3(path: &Path) -> Result<String, StorageError> {
    let mut file = File::open(path).map_err(|source| StorageError::Io {
        path: path.display().to_string(),
        source,
    })?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|source| StorageError::Io {
            path: path.display().to_string(),
            source,
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn system_time_to_ms(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(dur) => dur.as_millis() as i64,
        Err(err) => -(err.duration().as_millis() as i64),
    }
}

fn ms_to_system_time(ms: i64) -> SystemTime {
    if ms >= 0 {
        UNIX_EPOCH + Duration::from_millis(ms as u64)
    } else {
        UNIX_EPOCH
            .checked_sub(Duration::from_millis(ms.unsigned_abs()))
            .unwrap_or(UNIX_EPOCH)
    }
}

#[cfg(windows)]
fn normalize_root_path(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\?\") {
        return path;
    }
    if let Some(unc_rest) = raw.strip_prefix(r"\\") {
        return PathBuf::from(format!(r"\\?\UNC\{unc_rest}"));
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return PathBuf::from(format!(r"\\?\{raw}"));
    }
    path
}

#[cfg(not(windows))]
fn normalize_root_path(path: PathBuf) -> PathBuf {
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use synvero_core::FilterConfig;
    use tempfile::tempdir;

    #[test]
    fn probes_missing_and_marker_verified_targets() {
        let dir = tempdir().unwrap();
        let missing = LocalEndpoint::new(dir.path().join("does-not-exist"));
        assert!(matches!(
            missing.probe(None, false),
            ProbeStatus::TargetUnavailable { .. }
        ));

        let endpoint = LocalEndpoint::new(dir.path());
        assert!(matches!(
            endpoint.probe(Some("nas-1"), true),
            ProbeStatus::TargetIdentityMismatch { .. }
        ));

        endpoint.init_marker("nas-1").unwrap();
        assert_eq!(
            endpoint.probe(Some("nas-1"), true),
            ProbeStatus::Ready {
                marker_id: Some("nas-1".into())
            }
        );
    }

    #[test]
    fn atomic_write_scan_and_delete_roundtrip() {
        let dir = tempdir().unwrap();
        let endpoint = LocalEndpoint::new(dir.path());
        endpoint.init_marker("usb-backup").unwrap();

        let payload = b"hello synvero";
        let mut cursor = io::Cursor::new(payload);
        let written = endpoint
            .write_atomic("docs/hello.txt", &mut cursor, 1_700_000_000_000)
            .unwrap();
        assert_eq!(written, payload.len() as u64);

        let filter = PathFilter::from_config(&FilterConfig::default()).unwrap();
        let entries = endpoint.scan(&filter, true).unwrap();
        // Marker file must not appear in scan results
        assert_eq!(entries.len(), 1);
        let entry = entries.get("docs/hello.txt").unwrap();
        assert_eq!(entry.size, payload.len() as u64);
        assert!(entry.hash.is_some());

        endpoint.delete_file("docs/hello.txt").unwrap();
        let after = endpoint.scan(&filter, false).unwrap();
        assert!(after.is_empty());
    }
}
