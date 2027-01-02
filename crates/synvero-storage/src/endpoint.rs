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
    #[error("unsupported storage operation: {0}")]
    Unsupported(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndpointCapabilities {
    pub supports_recycle_bin: bool,
    pub supports_versioning: bool,
    pub supports_rename: bool,
    pub supports_content_hash: bool,
    pub supports_set_mtime: bool,
}

impl Default for EndpointCapabilities {
    fn default() -> Self {
        Self {
            supports_recycle_bin: true,
            supports_versioning: true,
            supports_rename: true,
            supports_content_hash: true,
            supports_set_mtime: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetMarker {
    pub marker_id: String,
    pub created_at_ms: i64,
}

/// Abstract storage endpoint implemented by local folders, SMB/UNC mounts,
/// and future remote backends (SFTP, WebDAV) without changing the sync planner.
pub trait Endpoint: Send + Sync {
    /// Reports which deletion/versioning/rename capabilities this endpoint supports (P0-02).
    fn capabilities(&self) -> EndpointCapabilities {
        EndpointCapabilities::default()
    }

    /// Returns true if this endpoint can safely honor the requested `DeletionPolicy` (P0-02).
    fn supports_deletion_policy(&self, policy: &DeletionPolicy) -> bool {
        let caps = self.capabilities();
        match policy {
            DeletionPolicy::Permanent => true,
            DeletionPolicy::RecycleBin => caps.supports_recycle_bin,
            DeletionPolicy::Versioning { .. } | DeletionPolicy::StaggeredVersioning { .. } => {
                caps.supports_versioning
            }
        }
    }

    /// If this endpoint points to a single file rather than a directory, returns its file name (P0-05).
    fn is_single_file(&self) -> Option<String> {
        None
    }

    /// Checks reachability and optional target marker identity.
    fn probe(&self, expected_marker_id: Option<&str>, require_marker: bool) -> ProbeStatus;

    /// Reads the existing `.synvero-target` identity marker if present (P1-09).
    fn read_existing_marker(&self) -> Result<Option<TargetMarker>, StorageError> {
        Ok(None)
    }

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

    /// Lightweight metadata lookup `(size, modified_ms)` for a single file, if it exists (P1-07).
    fn stat_file(&self, relative_path: &str) -> Result<Option<(u64, i64)>, StorageError> {
        if let Some(local) = self.local_file_path(relative_path) {
            return match std::fs::metadata(&local) {
                Ok(meta) if meta.is_file() => {
                    let ms = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    Ok(Some((meta.len(), ms)))
                }
                Ok(_) => Ok(None),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(source) => Err(StorageError::Io {
                    path: local.display().to_string(),
                    source,
                }),
            };
        }
        match self.open_read(relative_path) {
            Ok((mut reader, modified_ms)) => {
                let size = std::io::copy(&mut reader, &mut std::io::sink()).map_err(|source| {
                    StorageError::Io {
                        path: relative_path.to_string(),
                        source,
                    }
                })?;
                Ok(Some((size, modified_ms)))
            }
            Err(StorageError::NotFound(_)) => Ok(None),
            Err(StorageError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                Ok(None)
            }
            Err(err) => Err(err),
        }
    }

    /// Atomically writes a stream to `relative_path` (temp file -> flush -> mtime -> rename).
    /// Returns the number of bytes written.
    fn write_atomic(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
    ) -> Result<u64, StorageError>;

    /// Like `write_atomic`, but verifies that the staged byte count matches `expected_size`
    /// BEFORE publishing/replacing the live destination file (R06).
    fn write_atomic_expected_size(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
        expected_size: Option<u64>,
    ) -> Result<u64, StorageError> {
        let bytes = self.write_atomic(relative_path, reader, modified_ms)?;
        if let Some(exp) = expected_size {
            if bytes != exp {
                return Err(StorageError::Io {
                    path: relative_path.to_string(),
                    source: std::io::Error::other(format!(
                        "Transferred size mismatch for '{relative_path}': expected {exp} bytes, wrote {bytes} bytes"
                    )),
                });
            }
        }
        Ok(bytes)
    }

    /// Atomically stages `reader`, verifies exact byte length (`expected_size`) AND BLAKE3 content
    /// digest (`expected_hash`) BEFORE publishing/replacing `relative_path`, and returns `(bytes, blake3_hex)`.
    /// When `allow_overwrite` is `false`, publication MUST fail atomically with `AlreadyExists` if the
    /// destination already exists.
    fn write_staged_verified(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
        expected_size: Option<u64>,
        expected_hash: Option<&str>,
        allow_overwrite: bool,
    ) -> Result<(u64, String), StorageError> {
        let _ = (
            relative_path,
            reader,
            modified_ms,
            expected_size,
            expected_hash,
            allow_overwrite,
        );
        Err(StorageError::Unsupported(
            "Endpoint does not support pre-publish verified staging".into(),
        ))
    }

    /// Like `write_atomic_expected_size`, but atomically refuses to overwrite an already-existing
    /// file (used for all new-file creations so a file created after scan is never clobbered).
    fn write_new_exclusive(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
        expected_size: Option<u64>,
    ) -> Result<u64, StorageError> {
        let _ = (relative_path, reader, modified_ms, expected_size);
        Err(StorageError::Unsupported(
            "Endpoint does not guarantee atomic exclusive file creation".into(),
        ))
    }

    /// Preserves an existing file before overwriting according to `policy`.
    fn archive_before_overwrite(
        &self,
        relative_path: &str,
        policy: &DeletionPolicy,
    ) -> Result<(), StorageError>;

    /// Like `archive_before_overwrite`, also returning the relative path of the archived version
    /// copy when versioning is active so run manifests can record exact Undo targets (P1-08).
    fn archive_before_overwrite_returning_path(
        &self,
        relative_path: &str,
        policy: &DeletionPolicy,
    ) -> Result<Option<String>, StorageError> {
        self.archive_before_overwrite(relative_path, policy)?;
        Ok(None)
    }

    /// Archives an existing file according to `policy` WITHOUT pruning older versions yet (W09).
    /// Callers must call `prune_archived_versions` only after replacement/deletion and metadata
    /// persistence succeed.
    fn archive_without_pruning(
        &self,
        relative_path: &str,
        policy: &DeletionPolicy,
    ) -> Result<Option<String>, StorageError> {
        self.archive_before_overwrite_returning_path(relative_path, policy)
    }

    /// Applies retention pruning for `relative_path` after a verified update/delete/restore succeeds (W08/W09).
    fn prune_archived_versions(
        &self,
        _relative_path: &str,
        _policy: &DeletionPolicy,
    ) -> Result<(), StorageError> {
        Ok(())
    }

    /// Deletes a file at `relative_path` permanently.
    fn delete_file(&self, relative_path: &str) -> Result<(), StorageError>;

    /// Renames or moves a file in place within this endpoint.
    fn rename_file(&self, from_relative: &str, to_relative: &str) -> Result<(), StorageError>;

    /// Atomically renames a file without replacing an existing destination (V04, W21).
    /// Fails with `AlreadyExists` if `to_relative` already exists.
    fn rename_file_exclusive(
        &self,
        from_relative: &str,
        to_relative: &str,
    ) -> Result<(), StorageError> {
        let _ = (from_relative, to_relative);
        Err(StorageError::Unsupported(
            "Endpoint does not guarantee atomic exclusive rename".into(),
        ))
    }

    /// Returns available free space in bytes on the target filesystem if supported.
    fn available_space_bytes(&self) -> Option<u64> {
        None
    }

    /// Returns the direct local/SMB filesystem path for `relative_path` when supported,
    /// allowing block-level delta synchronization for large existing files.
    fn local_file_path(&self, _relative_path: &str) -> Option<std::path::PathBuf> {
        None
    }

    /// If `relative_path` is a symbolic link, returns its raw link target path.
    fn read_symlink(&self, _relative_path: &str) -> Result<Option<String>, StorageError> {
        Ok(None)
    }

    /// Creates or replaces a symbolic link at `relative_path` pointing to `link_target`.
    fn write_symlink(&self, relative_path: &str, _link_target: &str) -> Result<(), StorageError> {
        Err(StorageError::Io {
            path: relative_path.to_string(),
            source: std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "symlinks are not supported by this endpoint",
            ),
        })
    }

    /// Atomically creates a symbolic link at `relative_path` without replacing any existing entry.
    fn write_symlink_exclusive(
        &self,
        relative_path: &str,
        _link_target: &str,
    ) -> Result<(), StorageError> {
        let _ = relative_path;
        Err(StorageError::Unsupported(
            "Endpoint does not guarantee atomic exclusive symlink creation".into(),
        ))
    }

    /// Reads platform file permissions (POSIX mode bits on Unix, readonly flag on Windows).
    fn read_permissions(&self, _relative_path: &str) -> Result<Option<u32>, StorageError> {
        Ok(None)
    }

    /// Applies platform file permissions (POSIX mode bits on Unix, readonly flag on Windows).
    fn write_permissions(&self, _relative_path: &str, _mode: u32) -> Result<(), StorageError> {
        Ok(())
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
