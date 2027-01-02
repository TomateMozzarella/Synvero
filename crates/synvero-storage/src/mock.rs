use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use synvero_core::{normalize_relative_path, FileEntry, PathFilter, ProbeStatus};

use crate::endpoint::{Endpoint, StorageError, TargetMarker};

#[derive(Debug, Default)]
struct MockState {
    available: bool,
    marker_id: Option<String>,
    files: BTreeMap<String, (Vec<u8>, i64)>,
}

/// Deterministic in-memory Endpoint for fast unit/integration tests.
#[derive(Debug, Clone)]
pub struct MockEndpoint {
    state: Arc<Mutex<MockState>>,
}

impl Default for MockEndpoint {
    fn default() -> Self {
        Self::new()
    }
}

impl MockEndpoint {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(MockState {
                available: true,
                marker_id: None,
                files: BTreeMap::new(),
            })),
        }
    }

    pub fn set_available(&self, available: bool) {
        self.state.lock().unwrap().available = available;
    }

    pub fn insert_file(&self, relative_path: &str, content: impl Into<Vec<u8>>, modified_ms: i64) {
        let norm = normalize_relative_path(relative_path).unwrap();
        self.state
            .lock()
            .unwrap()
            .files
            .insert(norm, (content.into(), modified_ms));
    }

    pub fn get_file(&self, relative_path: &str) -> Option<Vec<u8>> {
        let norm = normalize_relative_path(relative_path).ok()?;
        self.state
            .lock()
            .unwrap()
            .files
            .get(&norm)
            .map(|(data, _)| data.clone())
    }
}

impl Endpoint for MockEndpoint {
    fn probe(&self, expected_marker_id: Option<&str>, require_marker: bool) -> ProbeStatus {
        let state = self.state.lock().unwrap();
        if !state.available {
            return ProbeStatus::TargetUnavailable {
                reason: "Mock endpoint offline".into(),
            };
        }

        if let Some(expected) = expected_marker_id {
            if state.marker_id.as_deref() != Some(expected) {
                return ProbeStatus::TargetIdentityMismatch {
                    expected: expected.into(),
                    actual: state.marker_id.clone(),
                };
            }
        } else if require_marker && state.marker_id.is_none() {
            return ProbeStatus::TargetIdentityMismatch {
                expected: "<any initialized marker>".into(),
                actual: None,
            };
        }

        ProbeStatus::Ready {
            marker_id: state.marker_id.clone(),
        }
    }

    fn init_marker(&self, marker_id: &str) -> Result<TargetMarker, StorageError> {
        let mut state = self.state.lock().unwrap();
        state.marker_id = Some(marker_id.to_string());
        Ok(TargetMarker {
            marker_id: marker_id.to_string(),
            created_at_ms: Utc::now().timestamp_millis(),
        })
    }

    fn scan(
        &self,
        filter: &PathFilter,
        compute_hash: bool,
    ) -> Result<BTreeMap<String, FileEntry>, StorageError> {
        let state = self.state.lock().unwrap();
        let mut out = BTreeMap::new();
        for (path, (bytes, modified_ms)) in &state.files {
            if !filter.allows(path) {
                continue;
            }
            let hash = if compute_hash {
                Some(blake3::hash(bytes).to_hex().to_string())
            } else {
                None
            };
            out.insert(
                path.clone(),
                FileEntry {
                    relative_path: path.clone(),
                    size: bytes.len() as u64,
                    modified_ms: *modified_ms,
                    hash,
                },
            );
        }
        Ok(out)
    }

    fn open_read(&self, relative_path: &str) -> Result<(Box<dyn Read + Send>, i64), StorageError> {
        let norm = normalize_relative_path(relative_path)?;
        let state = self.state.lock().unwrap();
        let (bytes, modified_ms) = state
            .files
            .get(&norm)
            .ok_or(StorageError::NotFound(norm))?;
        Ok((Box::new(Cursor::new(bytes.clone())), *modified_ms))
    }

    fn write_atomic(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
    ) -> Result<u64, StorageError> {
        let norm = normalize_relative_path(relative_path)?;
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf).map_err(|source| StorageError::Io {
            path: norm.clone(),
            source,
        })?;
        let len = buf.len() as u64;
        self.state
            .lock()
            .unwrap()
            .files
            .insert(norm, (buf, modified_ms));
        Ok(len)
    }

    fn write_atomic_expected_size(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
        expected_size: Option<u64>,
    ) -> Result<u64, StorageError> {
        self.write_staged_verified(relative_path, reader, modified_ms, expected_size, None, true)
            .map(|(n, _)| n)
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
        let norm = normalize_relative_path(relative_path)?;
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf).map_err(|source| StorageError::Io {
            path: norm.clone(),
            source,
        })?;
        let len = buf.len() as u64;
        if let Some(exp) = expected_size {
            if len != exp {
                return Err(StorageError::Io {
                    path: norm,
                    source: std::io::Error::other(format!(
                        "size mismatch: expected {exp}, got {len}"
                    )),
                });
            }
        }
        let hash = blake3::hash(&buf).to_hex().to_string();
        if let Some(exp_h) = expected_hash {
            if hash != exp_h {
                return Err(StorageError::Io {
                    path: norm,
                    source: std::io::Error::other(format!(
                        "content hash mismatch: expected {exp_h}, got {hash}"
                    )),
                });
            }
        }
        let mut state = self.state.lock().unwrap();
        if !allow_overwrite && state.files.contains_key(&norm) {
            return Err(StorageError::Io {
                path: norm,
                source: std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "destination already exists",
                ),
            });
        }
        state.files.insert(norm, (buf, modified_ms));
        Ok((len, hash))
    }

    fn write_new_exclusive(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
        expected_size: Option<u64>,
    ) -> Result<u64, StorageError> {
        self.write_staged_verified(
            relative_path,
            reader,
            modified_ms,
            expected_size,
            None,
            false,
        )
        .map(|(n, _)| n)
    }

    fn archive_before_overwrite(
        &self,
        relative_path: &str,
        policy: &synvero_core::DeletionPolicy,
    ) -> Result<(), StorageError> {
        let norm = normalize_relative_path(relative_path)?;
        if let synvero_core::DeletionPolicy::Versioning { folder_name, .. } = policy {
            let mut state = self.state.lock().unwrap();
            if let Some((bytes, mtime)) = state.files.get(&norm).cloned() {
                let ts = Utc::now().format("%Y%m%d-%H%M%S-%3f");
                let archived = format!("{folder_name}/{norm}.{ts}");
                state.files.insert(archived, (bytes, mtime));
            }
        }
        Ok(())
    }

    fn delete_file(&self, relative_path: &str) -> Result<(), StorageError> {
        let norm = normalize_relative_path(relative_path)?;
        self.state.lock().unwrap().files.remove(&norm);
        Ok(())
    }

    fn rename_file(&self, from_relative: &str, to_relative: &str) -> Result<(), StorageError> {
        let from = normalize_relative_path(from_relative)?;
        let to = normalize_relative_path(to_relative)?;
        let mut state = self.state.lock().unwrap();
        let entry = state
            .files
            .remove(&from)
            .ok_or(StorageError::NotFound(from))?;
        state.files.insert(to, entry);
        Ok(())
    }

    fn rename_file_exclusive(
        &self,
        from_relative: &str,
        to_relative: &str,
    ) -> Result<(), StorageError> {
        let from = normalize_relative_path(from_relative)?;
        let to = normalize_relative_path(to_relative)?;
        let mut state = self.state.lock().unwrap();
        if state.files.contains_key(&to) {
            return Err(StorageError::Io {
                path: to,
                source: std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "destination already exists",
                ),
            });
        }
        let entry = state
            .files
            .remove(&from)
            .ok_or(StorageError::NotFound(from))?;
        state.files.insert(to, entry);
        Ok(())
    }
}
