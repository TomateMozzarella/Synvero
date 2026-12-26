use std::collections::BTreeMap;
use std::io::Read;

use serde::{Deserialize, Serialize};
use synvero_core::{DeletionPolicy, FileEntry, PathError, PathFilter, ProbeStatus};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("I/O error at '{path}': {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid relative path: {0}")]
    InvalidPath(#[from] PathError),
    #[error("marker serialization error: {0}")]
    MarkerFormat(#[from] serde_json::Error),
    #[error("recycle bin error at '{path}': {message}")]
    Trash { path: String, message: String },
    #[error("entry not found: {0}")]
    NotFound(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetMarker {
    pub marker_id: String,
    pub created_at_ms: i64,
}

/// Abstract storage endpoint implemented by local folders, SMB/UNC mounts,
/// and future remote backends (SFTP, WebDAV) without changing the sync planner.
pub trait Endpoint: Send + Sync {
    /// Checks reachability and optional target marker identity.
    fn probe(&self, expected_marker_id: Option<&str>, require_marker: bool) -> ProbeStatus;

    /// Writes or updates the `.synvero-target` identity marker in the endpoint root.
    fn init_marker(&self, marker_id: &str) -> Result<TargetMarker, StorageError>;

    /// Scans files matching `filter`, optionally computing streaming BLAKE3 hashes.
    fn scan(
        &self,
        filter: &PathFilter,
        compute_hash: bool,
    ) -> Result<BTreeMap<String, FileEntry>, StorageError>;

    /// Opens a file for streaming read and returns `(reader, modified_ms)`.
    fn open_read(&self, relative_path: &str) -> Result<(Box<dyn Read + Send>, i64), StorageError>;

    /// Atomically writes a stream to `relative_path` (temp file -> flush -> mtime -> rename).
    /// Returns the number of bytes written.
    fn write_atomic(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
    ) -> Result<u64, StorageError>;

    /// Preserves an existing file before overwriting according to `policy`.
    fn archive_before_overwrite(
        &self,
        relative_path: &str,
        policy: &DeletionPolicy,
    ) -> Result<(), StorageError>;

    /// Deletes a file at `relative_path` permanently.
    fn delete_file(&self, relative_path: &str) -> Result<(), StorageError>;

    /// Renames or moves a file in place within this endpoint.
    fn rename_file(&self, from_relative: &str, to_relative: &str) -> Result<(), StorageError>;

    /// Returns available free space in bytes on the target filesystem if supported.
    fn available_space_bytes(&self) -> Option<u64> {
        None
    }

    /// Deletes a file at `relative_path` applying `policy` (Permanent, RecycleBin, or Versioning).
    fn delete_with_policy(
        &self,
        relative_path: &str,
        policy: &DeletionPolicy,
    ) -> Result<(), StorageError> {
        match policy {
            DeletionPolicy::Permanent => self.delete_file(relative_path),
            DeletionPolicy::RecycleBin
            | DeletionPolicy::Versioning { .. }
            | DeletionPolicy::StaggeredVersioning { .. } => {
                self.archive_before_overwrite(relative_path, policy)?;
                self.delete_file(relative_path)
            }
        }
    }
}
