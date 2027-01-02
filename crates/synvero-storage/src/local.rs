use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use synvero_core::{
    expand_path_macros, is_internal_artifact, normalize_relative_path, DeletionPolicy, FileEntry,
    PathFilter, ProbeStatus, SymlinkPolicy, DEFAULT_VERSIONS_DIR, TARGET_MARKER_FILENAME,
    TEMP_FILE_PREFIX,
};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::endpoint::{Endpoint, StorageError, TargetMarker};

#[derive(Debug, Clone)]
pub struct LocalEndpoint {
    root: PathBuf,
    symlink_policy: SymlinkPolicy,
}

struct VersionLocation {
    version_dir: PathBuf,
    rel_dir: Option<String>,
    stem: String,
    ext: Option<String>,
    folder: String,
}

impl LocalEndpoint {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let raw = root.into();
        let expanded = PathBuf::from(expand_path_macros(&raw.to_string_lossy()));
        Self {
            root: normalize_root_path(expanded),
            symlink_policy: SymlinkPolicy::Ignore,
        }
    }

    pub fn with_symlink_policy(mut self, policy: SymlinkPolicy) -> Self {
        self.symlink_policy = policy;
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn resolve_relative(&self, relative_path: &str) -> Result<PathBuf, StorageError> {
        let normalized = normalize_relative_path(relative_path)?;
        if fs::metadata(&self.root).is_ok_and(|m| m.is_file()) {
            // P0-05: A single-file endpoint may only resolve its own file name, never arbitrary
            // relative paths like `.synveroignore` or sibling files.
            let own_name = self
                .root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if normalized != own_name {
                return Err(StorageError::NotFound(format!(
                    "Single-file endpoint '{}' does not contain '{normalized}'",
                    self.root.display()
                )));
            }
            return Ok(self.root.clone());
        }
        let mut full = self.root.clone();
        for segment in normalized.split('/') {
            full.push(segment);
        }
        Ok(full)
    }

    /// P1-01: Explicitly cleans up orphaned `.synvero.tmp.*` transfer files older than `min_age`.
    /// Kept separate from `scan()` so preview/scan operations remain strictly read-only.
    pub fn cleanup_stale_temp_files(&self, min_age: Duration) -> usize {
        if !fs::metadata(&self.root).is_ok_and(|m| m.is_dir()) {
            return 0;
        }
        let mut removed = 0usize;
        for dent in WalkDir::new(&self.root).follow_links(false).into_iter().flatten() {
            if !dent.file_type().is_file() {
                continue;
            }
            let file_name = dent.file_name().to_string_lossy();
            if !file_name.starts_with(TEMP_FILE_PREFIX) {
                continue;
            }
            if let Ok(meta) = dent.metadata() {
                if let Ok(mtime) = meta.modified() {
                    if SystemTime::now()
                        .duration_since(mtime)
                        .is_ok_and(|age| age >= min_age)
                        && fs::remove_file(dent.path()).is_ok()
                    {
                        removed += 1;
                    }
                }
            }
        }
        removed
    }

    /// P1-02: Ensures that the nearest existing ancestor of `candidate` resolves inside `self.root`
    /// so a symlinked directory inside the sync tree can never redirect writes outside the root.
    fn ensure_path_within_root(&self, candidate: &Path) -> Result<(), StorageError> {
        let base_root = if fs::metadata(&self.root).is_ok_and(|m| m.is_file()) {
            self.root.parent().unwrap_or(&self.root)
        } else {
            &self.root
        };
        let Ok(canon_root) = fs::canonicalize(base_root) else {
            return Ok(());
        };
        let mut probe = candidate;
        loop {
            if let Ok(canon_probe) = fs::canonicalize(probe) {
                if !canon_probe.starts_with(&canon_root) {
                    return Err(StorageError::Io {
                        path: candidate.display().to_string(),
                        source: io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            format!(
                                "Path '{}' resolves outside endpoint root '{}'",
                                canon_probe.display(),
                                canon_root.display()
                            ),
                        ),
                    });
                }
                return Ok(());
            }
            match probe.parent() {
                Some(p) if p != probe => probe = p,
                _ => return Ok(()),
            }
        }
    }

    fn read_marker(&self) -> Result<Option<TargetMarker>, StorageError> {
        if fs::metadata(&self.root).is_ok_and(|m| m.is_file()) {
            return Ok(None);
        }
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

    fn resolve_version_location(
        &self,
        relative_path: &str,
        folder_name: &str,
    ) -> Result<VersionLocation, StorageError> {
        let normalized = normalize_relative_path(relative_path)?;
        let folder = folder_name.trim().trim_matches(['/', '\\']);
        let folder = if folder.is_empty() {
            DEFAULT_VERSIONS_DIR
        } else {
            folder
        };

        let (rel_dir, file_name) = match normalized.rsplit_once('/') {
            Some((d, f)) => (Some(d.to_string()), f),
            None => (None, normalized.as_str()),
        };

        let base_root = if fs::metadata(&self.root).is_ok_and(|m| m.is_file()) {
            self.root.parent().unwrap_or(&self.root).to_path_buf()
        } else {
            self.root.clone()
        };
        let mut version_dir = base_root.join(folder);
        if let Some(ref d) = rel_dir {
            for seg in d.split('/') {
                version_dir.push(seg);
            }
        }
        let (stem, ext) = split_stem_and_ext(file_name);
        Ok(VersionLocation {
            version_dir,
            rel_dir,
            stem: stem.to_string(),
            ext: ext.map(str::to_string),
            folder: folder.to_string(),
        })
    }

    fn archive_version_copy(
        &self,
        relative_path: &str,
        target_path: &Path,
        folder_name: &str,
    ) -> Result<(PathBuf, String, Option<String>, String), StorageError> {
        let VersionLocation {
            version_dir,
            rel_dir,
            stem,
            ext,
            folder,
        } = self.resolve_version_location(relative_path, folder_name)?;
        fs::create_dir_all(&version_dir).map_err(|source| StorageError::Io {
            path: version_dir.display().to_string(),
            source,
        })?;

        let stamp = Utc::now().format("%Y%m%d-%H%M%S-%3f");
        let mut archived_name = match ext.as_deref() {
            Some(e) => format!("{stem}.{stamp}.{e}"),
            None => format!("{stem}.{stamp}"),
        };
        let mut suffix_idx = 1u32;
        while version_dir.join(&archived_name).exists() {
            archived_name = match ext.as_deref() {
                Some(e) => format!("{stem}.{stamp}-{suffix_idx}.{e}"),
                None => format!("{stem}.{stamp}-{suffix_idx}"),
            };
            suffix_idx += 1;
        }
        let archived_path = version_dir.join(&archived_name);

        fs::copy(target_path, &archived_path).map_err(|source| StorageError::Io {
            path: archived_path.display().to_string(),
            source,
        })?;

        if let Ok(archived_file) = fs::OpenOptions::new().write(true).open(&archived_path) {
            let _ = archived_file.set_modified(SystemTime::now());
        }

        let archived_rel = match rel_dir {
            Some(d) => format!("{folder}/{d}/{archived_name}"),
            None => format!("{folder}/{archived_name}"),
        };

        Ok((version_dir, stem, ext, archived_rel))
    }

    fn write_staged_internal(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
        expected_size: Option<u64>,
        expected_hash: Option<&str>,
        allow_overwrite: bool,
    ) -> Result<(u64, String), StorageError> {
        let target_path = self.resolve_relative(relative_path)?;
        let parent = target_path.parent().unwrap_or(&self.root);
        // P1-02: Verify existing ancestor chain stays inside endpoint root before creating subdirs.
        self.ensure_path_within_root(parent)?;
        fs::create_dir_all(parent).map_err(|source| StorageError::Io {
            path: parent.display().to_string(),
            source,
        })?;
        self.ensure_path_within_root(parent)?;

        let temp_name = format!("{TEMP_FILE_PREFIX}{}", Uuid::new_v4());
        let temp_path = parent.join(temp_name);

        struct HashingCopyReader<'a> {
            inner: &'a mut dyn Read,
            hasher: blake3::Hasher,
        }
        impl Read for HashingCopyReader<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.inner.read(buf)?;
                if n > 0 {
                    self.hasher.update(&buf[..n]);
                }
                Ok(n)
            }
        }

        let copy_res = (|| -> io::Result<(u64, String)> {
            let file = File::create(&temp_path)?;
            let mut writer = BufWriter::new(file);
            let mut hashing = HashingCopyReader {
                inner: reader,
                hasher: blake3::Hasher::new(),
            };
            let bytes = io::copy(&mut hashing, &mut writer)?;
            writer.flush()?;
            let inner = writer.into_inner().map_err(io::IntoInnerError::into_error)?;
            inner.sync_all()?;
            // R06: Validate staged byte count BEFORE replacing the live destination file.
            if let Some(exp) = expected_size {
                if bytes != exp {
                    return Err(io::Error::other(format!(
                        "Source file '{relative_path}' changed size during transfer (expected {exp} bytes, staged {bytes} bytes); aborting before publish"
                    )));
                }
            }
            // W02: Validate staged BLAKE3 content hash BEFORE replacing the live destination file.
            let actual_hash = hashing.hasher.finalize().to_hex().to_string();
            if let Some(exp_h) = expected_hash {
                if actual_hash != exp_h {
                    return Err(io::Error::other(format!(
                        "Source file '{relative_path}' content hash changed during transfer (expected {exp_h}, staged {actual_hash}); aborting before publish"
                    )));
                }
            }
            inner.set_modified(ms_to_system_time(modified_ms))?;
            drop(inner);

            if allow_overwrite {
                replace_file(&temp_path, &target_path)?;
            } else {
                publish_file_exclusive(&temp_path, &target_path)?;
            }
            Ok((bytes, actual_hash))
        })();

        match copy_res {
            Ok(res) => Ok(res),
            Err(source) => {
                let _ = fs::remove_file(&temp_path);
                Err(StorageError::Io {
                    path: target_path.display().to_string(),
                    source,
                })
            }
        }
    }
}

impl Endpoint for LocalEndpoint {
    fn read_existing_marker(&self) -> Result<Option<TargetMarker>, StorageError> {
        self.read_marker()
    }

    fn is_single_file(&self) -> Option<String> {
        if fs::metadata(&self.root).is_ok_and(|m| m.is_file()) {
            self.root
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|s| !s.is_empty())
        } else {
            None
        }
    }

    fn probe(&self, expected_marker_id: Option<&str>, require_marker: bool) -> ProbeStatus {
        let meta = match fs::metadata(&self.root) {
            Ok(m) => m,
            Err(err) => {
                return ProbeStatus::TargetUnavailable {
                    reason: format!("Path '{}' is not accessible: {err}", self.root.display()),
                };
            }
        };

        // Single-file sync mode: allow a regular file as a valid endpoint unless a directory marker is required.
        if meta.is_file() {
            if require_marker || expected_marker_id.is_some() {
                return ProbeStatus::TargetIdentityMismatch {
                    expected: expected_marker_id
                        .unwrap_or("<any initialized marker>")
                        .to_string(),
                    actual: None,
                };
            }
            return ProbeStatus::Ready { marker_id: None };
        }

        if !meta.is_dir() {
            return ProbeStatus::TargetUnavailable {
                reason: format!(
                    "Path '{}' is neither a directory nor a regular file",
                    self.root.display()
                ),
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

        // Single-file endpoint: emit the single file keyed by its filename.
        if let Ok(meta) = fs::metadata(&self.root) {
            if meta.is_file() {
                let file_name = self
                    .root
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "file".to_string());
                let normalized = normalize_relative_path(&file_name)?;
                let modified_ms = system_time_to_ms(meta.modified().unwrap_or(UNIX_EPOCH));
                let hash = if compute_hash {
                    Some(hash_file_blake3(&self.root)?)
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
                return Ok(entries);
            }
        }

        let follow = self.symlink_policy == SymlinkPolicy::Follow;
        for item in WalkDir::new(&self.root).follow_links(follow) {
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

            if self.symlink_policy == SymlinkPolicy::Ignore && dent.path_is_symlink() {
                continue;
            }
            let is_copylink =
                self.symlink_policy == SymlinkPolicy::CopyLink && dent.path_is_symlink();
            if !is_copylink && !dent.file_type().is_file() {
                continue;
            }

            let rel = match dent.path().strip_prefix(&self.root) {
                Ok(r) => r,
                Err(_) => continue,
            };

            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let normalized = normalize_relative_path(&rel_str)?;
            let file_name = normalized.rsplit('/').next().unwrap_or(&normalized);
            if file_name.starts_with(TEMP_FILE_PREFIX) {
                // P1-01: Scan/preview is strictly read-only — skip temp files without deleting.
                continue;
            }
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
                if is_copylink {
                    let link_target = fs::read_link(dent.path())
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default();
                    Some(blake3::hash(link_target.as_bytes()).to_hex().to_string())
                } else {
                    Some(hash_file_blake3(dent.path())?)
                }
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

    fn stat_file(&self, relative_path: &str) -> Result<Option<(u64, i64)>, StorageError> {
        let full = self.resolve_relative(relative_path)?;
        let meta_res = if self.symlink_policy == SymlinkPolicy::CopyLink {
            fs::symlink_metadata(&full)
        } else {
            fs::metadata(&full)
        };
        match meta_res {
            Ok(meta)
                if meta.is_file()
                    || (self.symlink_policy == SymlinkPolicy::CopyLink
                        && meta.file_type().is_symlink()) =>
            {
                let ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                Ok(Some((meta.len(), ms)))
            }
            Ok(_) => Ok(None),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(StorageError::Io {
                path: full.display().to_string(),
                source,
            }),
        }
    }

    fn write_atomic(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
    ) -> Result<u64, StorageError> {
        self.write_atomic_expected_size(relative_path, reader, modified_ms, None)
    }

    fn write_atomic_expected_size(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
        expected_size: Option<u64>,
    ) -> Result<u64, StorageError> {
        self.write_staged_internal(relative_path, reader, modified_ms, expected_size, None, true)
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
        self.write_staged_internal(
            relative_path,
            reader,
            modified_ms,
            expected_size,
            expected_hash,
            allow_overwrite,
        )
    }

    fn write_new_exclusive(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
        expected_size: Option<u64>,
    ) -> Result<u64, StorageError> {
        self.write_staged_internal(relative_path, reader, modified_ms, expected_size, None, false)
            .map(|(n, _)| n)
    }

    fn archive_before_overwrite(
        &self,
        relative_path: &str,
        policy: &DeletionPolicy,
    ) -> Result<(), StorageError> {
        let _ = self.archive_before_overwrite_returning_path(relative_path, policy)?;
        Ok(())
    }

    fn archive_before_overwrite_returning_path(
        &self,
        relative_path: &str,
        policy: &DeletionPolicy,
    ) -> Result<Option<String>, StorageError> {
        let archived = self.archive_without_pruning(relative_path, policy)?;
        self.prune_archived_versions(relative_path, policy)?;
        Ok(archived)
    }

    fn archive_without_pruning(
        &self,
        relative_path: &str,
        policy: &DeletionPolicy,
    ) -> Result<Option<String>, StorageError> {
        let target_path = self.resolve_relative(relative_path)?;
        if !target_path.exists() {
            return Ok(None);
        }

        match policy {
            DeletionPolicy::Permanent => Ok(None),
            DeletionPolicy::RecycleBin => {
                let shell_path = strip_extended_prefix_for_shell(&target_path);
                trash::delete(&shell_path).map_err(|err| StorageError::Trash {
                    path: shell_path.display().to_string(),
                    message: err.to_string(),
                })?;
                Ok(None)
            }
            DeletionPolicy::Versioning { folder_name, .. }
            | DeletionPolicy::StaggeredVersioning { folder_name, .. } => {
                let (_version_dir, _stem, _ext, archived_rel) =
                    self.archive_version_copy(relative_path, &target_path, folder_name)?;
                Ok(Some(archived_rel))
            }
        }
    }

    fn prune_archived_versions(
        &self,
        relative_path: &str,
        policy: &DeletionPolicy,
    ) -> Result<(), StorageError> {
        match policy {
            DeletionPolicy::Versioning {
                folder_name,
                max_versions,
                max_age_days,
            } => {
                let loc = self.resolve_version_location(relative_path, folder_name)?;
                prune_versions(
                    &loc.version_dir,
                    &loc.stem,
                    loc.ext.as_deref(),
                    *max_versions,
                    *max_age_days,
                );
            }
            DeletionPolicy::StaggeredVersioning {
                folder_name,
                max_age_days,
            } => {
                let loc = self.resolve_version_location(relative_path, folder_name)?;
                prune_staggered_versions(
                    &loc.version_dir,
                    &loc.stem,
                    loc.ext.as_deref(),
                    *max_age_days,
                );
            }
            DeletionPolicy::Permanent | DeletionPolicy::RecycleBin => {}
        }
        Ok(())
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

    fn rename_file(&self, from_relative: &str, to_relative: &str) -> Result<(), StorageError> {
        let from_path = self.resolve_relative(from_relative)?;
        let to_path = self.resolve_relative(to_relative)?;
        if let Some(parent) = to_path.parent() {
            fs::create_dir_all(parent).map_err(|source| StorageError::Io {
                path: parent.display().to_string(),
                source,
            })?;
        }
        replace_file(&from_path, &to_path).map_err(|source| StorageError::Io {
            path: format!("{} -> {}", from_path.display(), to_path.display()),
            source,
        })
    }

    fn rename_file_exclusive(
        &self,
        from_relative: &str,
        to_relative: &str,
    ) -> Result<(), StorageError> {
        let from_path = self.resolve_relative(from_relative)?;
        let to_path = self.resolve_relative(to_relative)?;
        if let Some(parent) = to_path.parent() {
            fs::create_dir_all(parent).map_err(|source| StorageError::Io {
                path: parent.display().to_string(),
                source,
            })?;
        }
        publish_file_exclusive(&from_path, &to_path).map_err(|source| StorageError::Io {
            path: format!("{} -> {}", from_path.display(), to_path.display()),
            source,
        })
    }

    fn available_space_bytes(&self) -> Option<u64> {
        query_available_space_bytes(&self.root)
    }

    fn local_file_path(&self, relative_path: &str) -> Option<PathBuf> {
        self.resolve_relative(relative_path).ok()
    }

    fn read_symlink(&self, relative_path: &str) -> Result<Option<String>, StorageError> {
        let full = self.resolve_relative(relative_path)?;
        let meta = match fs::symlink_metadata(&full) {
            Ok(m) => m,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => {
                return Err(StorageError::Io {
                    path: full.display().to_string(),
                    source,
                });
            }
        };
        if !meta.file_type().is_symlink() {
            return Ok(None);
        }
        let target = fs::read_link(&full).map_err(|source| StorageError::Io {
            path: full.display().to_string(),
            source,
        })?;
        Ok(Some(target.to_string_lossy().to_string()))
    }

    fn write_symlink(&self, relative_path: &str, link_target: &str) -> Result<(), StorageError> {
        let target_path = self.resolve_relative(relative_path)?;
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).map_err(|source| StorageError::Io {
                path: parent.display().to_string(),
                source,
            })?;
        }
        if fs::symlink_metadata(&target_path).is_ok() {
            let _ = fs::remove_file(&target_path).or_else(|_| fs::remove_dir(&target_path));
        }
        create_os_symlink(link_target, &target_path, &self.root)
    }

    fn write_symlink_exclusive(
        &self,
        relative_path: &str,
        link_target: &str,
    ) -> Result<(), StorageError> {
        let target_path = self.resolve_relative(relative_path)?;
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).map_err(|source| StorageError::Io {
                path: parent.display().to_string(),
                source,
            })?;
        }
        // Atomically fails with AlreadyExists if any file, dir, or symlink already exists.
        create_os_symlink(link_target, &target_path, &self.root)
    }

    fn read_permissions(&self, relative_path: &str) -> Result<Option<u32>, StorageError> {
        let full = self.resolve_relative(relative_path)?;
        let meta = fs::metadata(&full).map_err(|source| StorageError::Io {
            path: full.display().to_string(),
            source,
        })?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            Ok(Some(meta.permissions().mode()))
        }

        #[cfg(windows)]
        {
            let mode = if meta.permissions().readonly() {
                0o444
            } else {
                0o666
            };
            Ok(Some(mode))
        }
    }

    fn write_permissions(&self, relative_path: &str, mode: u32) -> Result<(), StorageError> {
        let full = self.resolve_relative(relative_path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&full, fs::Permissions::from_mode(mode)).map_err(|source| {
                StorageError::Io {
                    path: full.display().to_string(),
                    source,
                }
            })?;
        }
        #[cfg(windows)]
        {
            let mut perms = fs::metadata(&full)
                .map_err(|source| StorageError::Io {
                    path: full.display().to_string(),
                    source,
                })?
                .permissions();
            perms.set_readonly((mode & 0o222) == 0);
            fs::set_permissions(&full, perms).map_err(|source| StorageError::Io {
                path: full.display().to_string(),
                source,
            })?;
        }
        Ok(())
    }
}

fn create_os_symlink(link_target: &str, target_path: &Path, root: &Path) -> Result<(), StorageError> {
    #[cfg(unix)]
    {
        let _ = root;
        std::os::unix::fs::symlink(link_target, target_path).map_err(|source| StorageError::Io {
            path: target_path.display().to_string(),
            source,
        })?;
    }

    #[cfg(windows)]
    {
        let resolved_target = if Path::new(link_target).is_absolute() {
            PathBuf::from(link_target)
        } else {
            target_path.parent().unwrap_or(root).join(link_target)
        };
        let res = if resolved_target.is_dir() {
            std::os::windows::fs::symlink_dir(link_target, target_path)
        } else {
            std::os::windows::fs::symlink_file(link_target, target_path)
        };
        res.map_err(|source| StorageError::Io {
            path: target_path.display().to_string(),
            source,
        })?;
    }

    Ok(())
}

#[cfg(windows)]
fn query_available_space_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;

    extern "system" {
        fn GetDiskFreeSpaceExW(
            directory_name: *const u16,
            free_bytes_available: *mut u64,
            total_bytes: *mut u64,
            total_free_bytes: *mut u64,
        ) -> i32;
    }

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free_avail: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    // SAFETY: `wide` is a NUL-terminated UTF-16 string and output pointers are valid stack locals.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_avail,
            &mut total,
            &mut total_free,
        )
    };
    if ok != 0 {
        Some(free_avail)
    } else {
        None
    }
}

#[cfg(not(windows))]
fn query_available_space_bytes(path: &Path) -> Option<u64> {
    let output = std::process::Command::new("df")
        .arg("-kP")
        .arg(path)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let data_line = stdout.lines().nth(1)?;
    let avail_kb: u64 = data_line.split_whitespace().nth(3)?.parse().ok()?;
    Some(avail_kb.saturating_mul(1024))
}

fn split_stem_and_ext(file_name: &str) -> (&str, Option<&str>) {
    match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => (stem, Some(ext)),
        _ => (file_name, None),
    }
}

fn parse_version_stamp_key(stamp: &str) -> Option<(&str, u32)> {
    // Expected format: YYYYMMDD-HHMMSS-mmm (19 chars) with optional `-N` collision suffix.
    let base = stamp.get(..19)?;
    let bytes = base.as_bytes();
    let valid_base = bytes[0..8].iter().all(u8::is_ascii_digit)
        && bytes[8] == b'-'
        && bytes[9..15].iter().all(u8::is_ascii_digit)
        && bytes[15] == b'-'
        && bytes[16..19].iter().all(u8::is_ascii_digit);
    if !valid_base {
        return None;
    }
    let rest = &stamp[19..];
    if rest.is_empty() {
        return Some((base, 0));
    }
    let digits = rest.strip_prefix('-')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let suffix = digits.parse::<u32>().ok()?;
    Some((base, suffix))
}

fn extract_version_sort_key<'a>(
    candidate: &'a str,
    stem: &str,
    ext: Option<&str>,
) -> Option<(&'a str, u32)> {
    let after_stem = candidate.strip_prefix(stem)?;
    let after_dot = after_stem.strip_prefix('.')?;
    match ext {
        Some(e) => {
            let suffix = format!(".{e}");
            after_dot
                .strip_suffix(&suffix)
                .and_then(parse_version_stamp_key)
        }
        None => parse_version_stamp_key(after_dot),
    }
}

#[cfg(test)]
fn is_version_of(candidate: &str, stem: &str, ext: Option<&str>) -> bool {
    extract_version_sort_key(candidate, stem, ext).is_some()
}

fn prune_versions(
    version_dir: &Path,
    stem: &str,
    ext: Option<&str>,
    max_versions: u32,
    max_age_days: u32,
) {
    let Ok(read_dir) = fs::read_dir(version_dir) else {
        return;
    };

    let mut matching: Vec<(PathBuf, (String, u32), Option<SystemTime>)> = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some((base, suffix)) = extract_version_sort_key(&name, stem, ext) {
            let mtime = entry.metadata().ok().and_then(|m| m.modified().ok());
            matching.push((path, (base.to_string(), suffix), mtime));
        }
    }

    // Sort newest first using parsed (YYYYMMDD-HHMMSS-mmm, numeric collision suffix) so
    // same-millisecond snapshots (`STAMP`, `STAMP-1`, ..., `STAMP-10`) order accurately.
    matching.sort_by(|a, b| b.1.cmp(&a.1));

    let cutoff = if max_age_days > 0 {
        SystemTime::now().checked_sub(Duration::from_secs(u64::from(max_age_days) * 86_400))
    } else {
        None
    };

    for (idx, (path, _, mtime)) in matching.into_iter().enumerate() {
        let exceeds_count = max_versions > 0 && idx >= max_versions as usize;
        let exceeds_age = match (cutoff, mtime) {
            (Some(limit), Some(ts)) => ts < limit,
            _ => false,
        };
        if exceeds_count || exceeds_age {
            let _ = fs::remove_file(path);
        }
    }
}

/// Syncthing-inspired staggered pruning:
/// - First hour: keep at most 1 version per 30-second bucket
/// - First 24 hours: keep at most 1 version per hour
/// - First 30 days: keep at most 1 version per day
/// - Older (up to `max_age_days`): keep at most 1 version per week
fn prune_staggered_versions(version_dir: &Path, stem: &str, ext: Option<&str>, max_age_days: u32) {
    let Ok(read_dir) = fs::read_dir(version_dir) else {
        return;
    };

    let now = SystemTime::now();
    let max_age_secs = if max_age_days > 0 {
        Some(u64::from(max_age_days) * 86_400)
    } else {
        None
    };

    let mut matching: Vec<(PathBuf, (String, u32), u64)> = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some((base, suffix)) = extract_version_sort_key(&name, stem, ext) {
            let age_secs = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|ts| now.duration_since(ts).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            matching.push((path, (base.to_string(), suffix), age_secs));
        }
    }

    // Newest first so each bucket keeps its most recent snapshot.
    matching.sort_by(|a, b| b.1.cmp(&a.1));

    let mut occupied_buckets = std::collections::HashSet::<(u8, u64)>::new();
    for (path, _, age_secs) in matching {
        if let Some(limit) = max_age_secs {
            if age_secs > limit {
                let _ = fs::remove_file(path);
                continue;
            }
        }
        let bucket = if age_secs < 3_600 {
            (0u8, age_secs / 30)
        } else if age_secs < 86_400 {
            (1u8, age_secs / 3_600)
        } else if age_secs < 30 * 86_400 {
            (2u8, age_secs / 86_400)
        } else {
            (3u8, age_secs / (7 * 86_400))
        };
        if !occupied_buckets.insert(bucket) {
            let _ = fs::remove_file(path);
        }
    }
}

fn strip_extended_prefix_for_shell(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    if let Some(local) = raw.strip_prefix(r"\\?\") {
        return PathBuf::from(local);
    }
    path.to_path_buf()
}

#[cfg(not(windows))]
fn replace_file(temp_path: &Path, target_path: &Path) -> io::Result<()> {
    fs::rename(temp_path, target_path)
}

#[cfg(windows)]
fn replace_file(temp_path: &Path, target_path: &Path) -> io::Result<()> {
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
        Err(io::Error::last_os_error())
    }
}

/// N05: Atomically publishes `temp_path` to `target_path` ONLY if `target_path` does not exist.
/// Returns `ErrorKind::AlreadyExists` without touching an existing destination file.
#[cfg(not(windows))]
fn publish_file_exclusive(temp_path: &Path, target_path: &Path) -> io::Result<()> {
    fs::hard_link(temp_path, target_path)?;
    let _ = fs::remove_file(temp_path);
    Ok(())
}

#[cfg(windows)]
fn publish_file_exclusive(temp_path: &Path, target_path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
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
    let ok = unsafe { MoveFileExW(from_w.as_ptr(), to_w.as_ptr(), MOVEFILE_WRITE_THROUGH) };
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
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

/// Parses `[VolumeLabel]\Subpath` (or `[VolumeLabel]/Subpath`) syntax for removable USB drives
/// whose drive letters may change between reconnects.
pub fn parse_volume_label_path(raw: &str) -> Option<(&str, &str)> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix('[')?;
    let end = rest.find(']')?;
    let label = rest[..end].trim();
    if label.is_empty() {
        return None;
    }
    let after = rest[end + 1..].trim_start_matches(['\\', '/']);
    Some((label, after))
}

#[cfg(windows)]
fn resolve_volume_label_root(label: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStrExt;

    extern "system" {
        fn GetVolumeInformationW(
            root_path_name: *const u16,
            volume_name_buffer: *mut u16,
            volume_name_size: u32,
            volume_serial_number: *mut u32,
            maximum_component_length: *mut u32,
            file_system_flags: *mut u32,
            file_system_name_buffer: *mut u16,
            file_system_name_size: u32,
        ) -> i32;
    }

    for letter in b'A'..=b'Z' {
        let drive = format!("{}:\\", letter as char);
        let wide_drive: Vec<u16> = std::ffi::OsStr::new(&drive)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut vol_buf = [0u16; 261];
        // SAFETY: `wide_drive` is NUL-terminated UTF-16 and `vol_buf` has capacity 261 UTF-16 units.
        let ok = unsafe {
            GetVolumeInformationW(
                wide_drive.as_ptr(),
                vol_buf.as_mut_ptr(),
                vol_buf.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        };
        if ok != 0 {
            let nul_pos = vol_buf.iter().position(|&c| c == 0).unwrap_or(vol_buf.len());
            let found = String::from_utf16_lossy(&vol_buf[..nul_pos]);
            if found.eq_ignore_ascii_case(label) {
                return Some(PathBuf::from(drive));
            }
        }
    }
    None
}

#[cfg(windows)]
fn normalize_root_path(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some((label, sub)) = parse_volume_label_path(&raw) {
        if let Some(mut drive_root) = resolve_volume_label_root(label) {
            if !sub.is_empty() {
                for seg in sub.split(['\\', '/']).filter(|s| !s.is_empty()) {
                    drive_root.push(seg);
                }
            }
            return normalize_root_path(drive_root);
        }
        return path;
    }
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

    #[test]
    fn versioning_archives_and_prunes_by_max_versions() {
        let dir = tempdir().unwrap();
        let endpoint = LocalEndpoint::new(dir.path());
        let policy = DeletionPolicy::Versioning {
            folder_name: DEFAULT_VERSIONS_DIR.to_string(),
            max_versions: 2,
            max_age_days: 30,
        };

        for version in 1..=3 {
            let mut cursor = io::Cursor::new(format!("v{version}").into_bytes());
            if version > 1 {
                endpoint
                    .archive_before_overwrite("notes/todo.txt", &policy)
                    .unwrap();
                std::thread::sleep(Duration::from_millis(5));
            }
            endpoint
                .write_atomic("notes/todo.txt", &mut cursor, 1_700_000_000_000 + version * 1000)
                .unwrap();
        }

        // Delete with policy archives v3 as well, then prunes to max 2 versions.
        endpoint.delete_with_policy("notes/todo.txt", &policy).unwrap();

        let versions_dir = dir.path().join(DEFAULT_VERSIONS_DIR).join("notes");
        let archived: Vec<_> = fs::read_dir(&versions_dir)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert_eq!(archived.len(), 2);

        // Scan must never expose .synvero-versions files.
        let filter = PathFilter::from_config(&FilterConfig::default()).unwrap();
        assert!(endpoint.scan(&filter, false).unwrap().is_empty());
    }

    #[test]
    fn p1_01_scan_is_read_only_and_explicit_cleanup_removes_stale_temps() {
        let dir = tempdir().unwrap();
        let endpoint = LocalEndpoint::new(dir.path());

        let stale = dir.path().join(format!("{TEMP_FILE_PREFIX}stale-crash"));
        let fresh = dir.path().join(format!("{TEMP_FILE_PREFIX}active-now"));
        fs::write(&stale, b"partial").unwrap();
        fs::write(&fresh, b"writing").unwrap();

        let two_hours_ago = SystemTime::now() - Duration::from_secs(7200);
        fs::OpenOptions::new()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_modified(two_hours_ago)
            .unwrap();

        let filter = PathFilter::from_config(&FilterConfig::default()).unwrap();
        let entries = endpoint.scan(&filter, false).unwrap();
        assert!(entries.is_empty());
        assert!(stale.exists(), "scan() must be strictly read-only");
        assert!(fresh.exists(), "fresh .synvero.tmp.* must remain untouched");

        let removed = endpoint.cleanup_stale_temp_files(Duration::from_secs(3600));
        assert_eq!(removed, 1);
        assert!(!stale.exists(), "explicit cleanup removes stale temp files");
        assert!(fresh.exists(), "fresh temp file remains untouched");
    }

    #[test]
    fn p0_09_pruning_never_deletes_versions_of_similarly_named_files() {
        assert!(is_version_of("report.20261230-101500-123.txt", "report", Some("txt")));
        assert!(!is_version_of(
            "report.final.20261230-101500-123.txt",
            "report",
            Some("txt")
        ));
        assert!(!is_version_of("report.v2.txt", "report", Some("txt")));
    }

    #[test]
    fn p0_05_single_file_endpoint_rejects_unrelated_relative_paths() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("budget.xlsx");
        fs::write(&file, b"*.xlsx\n").unwrap();

        let ep = LocalEndpoint::new(&file);
        assert_eq!(ep.is_single_file().as_deref(), Some("budget.xlsx"));
        assert!(ep.open_read(".synveroignore").is_err());
        assert!(ep.open_read("budget.xlsx").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn p1_02_write_atomic_blocks_symlinked_parent_escape() {
        let root_dir = tempdir().unwrap();
        let outside_dir = tempdir().unwrap();
        let link_path = root_dir.path().join("escaped");
        std::os::unix::fs::symlink(outside_dir.path(), &link_path).unwrap();

        let ep = LocalEndpoint::new(root_dir.path());
        let mut cursor = io::Cursor::new(b"evil payload".as_slice());
        let err = ep.write_atomic("escaped/pwn.txt", &mut cursor, 1_000).unwrap_err();
        assert!(
            err.to_string().contains("outside endpoint root"),
            "expected outside-root rejection for symlinked parent escape, got: {err:?}"
        );
        assert!(!outside_dir.path().join("pwn.txt").exists());
    }
}
