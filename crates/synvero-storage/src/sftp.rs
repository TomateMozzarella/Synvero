use std::collections::BTreeMap;
use std::io::{self, Cursor, Read, Write};
use std::process::{Command, Stdio};

use chrono::Utc;
use synvero_core::{
    is_internal_artifact, normalize_relative_path, DeletionPolicy, FileEntry, PathFilter,
    ProbeStatus, TARGET_MARKER_FILENAME,
};

use crate::endpoint::{Endpoint, StorageError, TargetMarker};

/// SFTP / SSH storage endpoint (`sftp://[user@]host[:port]/remote/path`).
///
/// Uses the native OS OpenSSH client (`ssh`) with `BatchMode=yes` and
/// `StrictHostKeyChecking=yes` so existing `~/.ssh/known_hosts`, `ssh-agent`,
/// and encrypted keys work securely on both Windows 11 and Linux without C-library deps.
#[derive(Debug, Clone)]
pub struct SftpEndpoint {
    target_host: String,
    port: u16,
    remote_root: String,
}

impl SftpEndpoint {
    pub fn from_uri(raw: &str) -> Result<Self, StorageError> {
        let rest = raw
            .trim()
            .strip_prefix("sftp://")
            .ok_or_else(|| StorageError::NotFound(format!("Invalid SFTP URI: {raw}")))?;
        let slash_idx = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..slash_idx];
        let remote_root = if slash_idx < rest.len() {
            rest[slash_idx..].trim_end_matches('/').to_string()
        } else {
            "/".to_string()
        };
        let (target_host, port) = if let Some(colon) = authority.rfind(':') {
            if let Ok(p) = authority[colon + 1..].parse::<u16>() {
                (authority[..colon].to_string(), p)
            } else {
                (authority.to_string(), 22)
            }
        } else {
            (authority.to_string(), 22)
        };
        if target_host.is_empty() {
            return Err(StorageError::NotFound(format!("Missing SFTP host in: {raw}")));
        }
        Ok(Self {
            target_host,
            port,
            remote_root: if remote_root.is_empty() {
                "/".to_string()
            } else {
                remote_root
            },
        })
    }

    fn ssh_cmd(&self) -> Command {
        let mut cmd = Command::new("ssh");
        cmd.args([
            "-p",
            &self.port.to_string(),
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "ConnectTimeout=8",
            &self.target_host,
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd
    }

    fn remote_path(&self, relative_path: &str) -> Result<String, StorageError> {
        let norm = normalize_relative_path(relative_path)?;
        if self.remote_root == "/" {
            Ok(format!("/{norm}"))
        } else {
            Ok(format!("{}/{norm}", self.remote_root))
        }
    }

    fn read_marker(&self) -> Result<Option<TargetMarker>, StorageError> {
        let full = self.remote_path(TARGET_MARKER_FILENAME)?;
        let out = self
            .ssh_cmd()
            .arg(format!("cat -- {}", shell_quote(&full)))
            .output()
            .map_err(|source| StorageError::Io {
                path: full.clone(),
                source,
            })?;
        if !out.status.success() {
            return Ok(None);
        }
        let marker: TargetMarker = serde_json::from_slice(&out.stdout)?;
        Ok(Some(marker))
    }
}

impl Endpoint for SftpEndpoint {
    fn capabilities(&self) -> crate::endpoint::EndpointCapabilities {
        crate::endpoint::EndpointCapabilities {
            supports_recycle_bin: false,
            supports_versioning: false,
            supports_rename: true,
            supports_content_hash: false,
            supports_set_mtime: true,
        }
    }

    fn read_existing_marker(&self) -> Result<Option<TargetMarker>, StorageError> {
        self.read_marker()
    }

    fn probe(&self, expected_marker_id: Option<&str>, require_marker: bool) -> ProbeStatus {
        let check = self
            .ssh_cmd()
            .arg(format!("test -d {}", shell_quote(&self.remote_root)))
            .output();
        match check {
            Ok(out) if out.status.success() => {}
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return ProbeStatus::TargetUnavailable {
                    reason: format!(
                        "SFTP '{}' unavailable: {}",
                        self.target_host,
                        if stderr.is_empty() {
                            "remote directory missing or host key not trusted".to_string()
                        } else {
                            stderr
                        }
                    ),
                };
            }
            Err(err) => {
                return ProbeStatus::TargetUnavailable {
                    reason: format!("SSH client error: {err}"),
                };
            }
        }

        let actual_marker = match self.read_marker() {
            Ok(m) => m.map(|x| x.marker_id),
            Err(err) => {
                return ProbeStatus::TargetUnavailable {
                    reason: format!("SFTP marker error: {err}"),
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
        let marker = TargetMarker {
            marker_id: marker_id.to_string(),
            created_at_ms: Utc::now().timestamp_millis(),
        };
        let payload = serde_json::to_vec_pretty(&marker)?;
        let mut cursor = Cursor::new(payload);
        self.write_atomic(TARGET_MARKER_FILENAME, &mut cursor, marker.created_at_ms)?;
        Ok(marker)
    }

    fn scan(
        &self,
        filter: &PathFilter,
        compute_hash: bool,
    ) -> Result<BTreeMap<String, FileEntry>, StorageError> {
        if compute_hash {
            return Err(StorageError::Unsupported(
                "SFTP endpoint does not support server-side BLAKE3 content hashing; use Size & Time comparison or a local/SMB/WebDAV endpoint.".into(),
            ));
        }
        // List files as: "<size>\t<mtime_secs>\t<relative_path>"
        let script = format!(
            "cd {} && find . -type f -printf '%s\\t%T@\\t%P\\n'",
            shell_quote(&self.remote_root)
        );
        let out = self
            .ssh_cmd()
            .arg(script)
            .output()
            .map_err(|source| StorageError::Io {
                path: self.remote_root.clone(),
                source,
            })?;
        if !out.status.success() {
            return Err(StorageError::Io {
                path: self.remote_root.clone(),
                source: io::Error::other(String::from_utf8_lossy(&out.stderr).to_string()),
            });
        }

        let mut map = BTreeMap::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut parts = line.splitn(3, '\t');
            let Some(size_s) = parts.next() else { continue };
            let Some(mtime_s) = parts.next() else { continue };
            let Some(rel_s) = parts.next() else { continue };
            let normalized = match normalize_relative_path(rel_s) {
                Ok(n) => n,
                Err(_) => continue,
            };
            if is_internal_artifact(&normalized) || !filter.allows(&normalized) {
                continue;
            }
            let size = size_s.trim().parse::<u64>().unwrap_or(0);
            let mtime_secs = mtime_s
                .trim()
                .split('.')
                .next()
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);
            map.insert(
                normalized.clone(),
                FileEntry {
                    relative_path: normalized,
                    size,
                    modified_ms: mtime_secs * 1000,
                    hash: None,
                },
            );
        }
        Ok(map)
    }

    fn open_read(&self, relative_path: &str) -> Result<(Box<dyn Read + Send>, i64), StorageError> {
        let full = self.remote_path(relative_path)?;
        // P1-12: Query actual remote mtime instead of fabricating Utc::now().
        let mtime_ms = self
            .ssh_cmd()
            .arg(format!("stat -c '%Y' -- {}", shell_quote(&full)))
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<i64>().ok())
            .map(|s| s * 1000)
            .unwrap_or_else(|| Utc::now().timestamp_millis());
        let out = self
            .ssh_cmd()
            .arg(format!("cat -- {}", shell_quote(&full)))
            .output()
            .map_err(|source| StorageError::Io {
                path: full.clone(),
                source,
            })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let lower = stderr.to_ascii_lowercase();
            if lower.contains("no such file") || lower.contains("not found") {
                return Err(StorageError::NotFound(full));
            }
            return Err(StorageError::Io {
                path: full,
                source: io::Error::other(stderr.trim().to_string()),
            });
        }
        Ok((Box::new(Cursor::new(out.stdout)), mtime_ms))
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
        self.write_staged_sftp(relative_path, reader, modified_ms, expected_size, None, true)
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
        self.write_staged_sftp(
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
        self.write_staged_sftp(relative_path, reader, modified_ms, expected_size, None, false)
            .map(|(n, _)| n)
    }

    fn archive_before_overwrite(
        &self,
        relative_path: &str,
        policy: &DeletionPolicy,
    ) -> Result<(), StorageError> {
        match policy {
            DeletionPolicy::Permanent => Ok(()),
            DeletionPolicy::RecycleBin
            | DeletionPolicy::Versioning { .. }
            | DeletionPolicy::StaggeredVersioning { .. } => Err(StorageError::Unsupported(format!(
                "SFTP endpoint does not support archiving/versioning policy {policy:?} for '{relative_path}'."
            ))),
        }
    }

    fn delete_file(&self, relative_path: &str) -> Result<(), StorageError> {
        let full = self.remote_path(relative_path)?;
        let out = self
            .ssh_cmd()
            .arg(format!("rm -f -- {}", shell_quote(&full)))
            .output()
            .map_err(|source| StorageError::Io {
                path: full.clone(),
                source,
            })?;
        if !out.status.success() {
            return Err(StorageError::Io {
                path: full,
                source: io::Error::other(String::from_utf8_lossy(&out.stderr).to_string()),
            });
        }
        Ok(())
    }

    fn rename_file(&self, from_relative: &str, to_relative: &str) -> Result<(), StorageError> {
        let from = self.remote_path(from_relative)?;
        let to = self.remote_path(to_relative)?;
        let parent = to.rsplit_once('/').map(|(p, _)| p).unwrap_or("/");
        let out = self
            .ssh_cmd()
            .arg(format!(
                "mkdir -p {} && mv -f -- {} {}",
                shell_quote(parent),
                shell_quote(&from),
                shell_quote(&to)
            ))
            .output()
            .map_err(|source| StorageError::Io {
                path: from.clone(),
                source,
            })?;
        if !out.status.success() {
            return Err(StorageError::Io {
                path: from,
                source: io::Error::other(String::from_utf8_lossy(&out.stderr).to_string()),
            });
        }
        Ok(())
    }

    fn rename_file_exclusive(
        &self,
        from_relative: &str,
        to_relative: &str,
    ) -> Result<(), StorageError> {
        let from = self.remote_path(from_relative)?;
        let to = self.remote_path(to_relative)?;
        let parent = to.rsplit_once('/').map(|(p, _)| p).unwrap_or("/");
        // Atomic POSIX hard-link publish refuses to replace an existing destination.
        let out = self
            .ssh_cmd()
            .arg(format!(
                "mkdir -p {} && ln -- {} {} && rm -f -- {}",
                shell_quote(parent),
                shell_quote(&from),
                shell_quote(&to),
                shell_quote(&from)
            ))
            .output()
            .map_err(|source| StorageError::Io {
                path: from.clone(),
                source,
            })?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            if stderr.to_ascii_lowercase().contains("file exists") {
                return Err(StorageError::Io {
                    path: to,
                    source: io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("Destination '{to_relative}' already exists on SFTP remote"),
                    ),
                });
            }
            return Err(StorageError::Io {
                path: from,
                source: io::Error::other(stderr.trim().to_string()),
            });
        }
        Ok(())
    }
}

impl SftpEndpoint {
    fn write_staged_sftp(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
        expected_size: Option<u64>,
        expected_hash: Option<&str>,
        allow_overwrite: bool,
    ) -> Result<(u64, String), StorageError> {
        let full = self.remote_path(relative_path)?;
        let parent = full.rsplit_once('/').map(|(p, _)| p).unwrap_or("/");
        // P1-11: Unique sibling staging filename + two-phase upload/publish so a local read error
        // can NEVER cause the remote shell to move a partial file onto the live destination.
        let tmp = format!("{parent}/.synvero.tmp.{}", uuid::Uuid::new_v4());
        let stage_cmd = format!(
            "mkdir -p {} && cat > {}",
            shell_quote(parent),
            shell_quote(&tmp),
        );
        let mut child = self
            .ssh_cmd()
            .arg(stage_cmd)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|source| StorageError::Io {
                path: full.clone(),
                source,
            })?;

        struct HashingReader<'a> {
            inner: &'a mut dyn Read,
            hasher: blake3::Hasher,
        }
        impl Read for HashingReader<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.inner.read(buf)?;
                if n > 0 {
                    self.hasher.update(&buf[..n]);
                }
                Ok(n)
            }
        }

        let mut hashing = HashingReader {
            inner: reader,
            hasher: blake3::Hasher::new(),
        };
        let copy_res = (|| -> io::Result<u64> {
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| io::Error::other("ssh child stdin unavailable"))?;
            let written = io::copy(&mut hashing, &mut stdin)?;
            stdin.flush()?;
            drop(stdin);
            Ok(written)
        })();

        let written = match copy_res {
            Ok(n) => n,
            Err(source) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = self
                    .ssh_cmd()
                    .arg(format!("rm -f -- {}", shell_quote(&tmp)))
                    .output();
                return Err(StorageError::Io { path: full, source });
            }
        };
        let actual_hash = hashing.hasher.finalize().to_hex().to_string();

        let out = child.wait_with_output().map_err(|source| StorageError::Io {
            path: full.clone(),
            source,
        })?;
        if !out.status.success() {
            let _ = self
                .ssh_cmd()
                .arg(format!("rm -f -- {}", shell_quote(&tmp)))
                .output();
            return Err(StorageError::Io {
                path: full,
                source: io::Error::other(String::from_utf8_lossy(&out.stderr).to_string()),
            });
        }

        // R06: Verify staged byte count against expected_size BEFORE publishing.
        if let Some(exp) = expected_size {
            if written != exp {
                let _ = self
                    .ssh_cmd()
                    .arg(format!("rm -f -- {}", shell_quote(&tmp)))
                    .output();
                return Err(StorageError::Io {
                    path: full,
                    source: io::Error::other(format!(
                        "SFTP upload size mismatch (expected {exp} bytes, staged {written} bytes); aborting before publish"
                    )),
                });
            }
        }

        // W02: Verify staged BLAKE3 content hash BEFORE publishing.
        if let Some(exp_h) = expected_hash {
            if actual_hash != exp_h {
                let _ = self
                    .ssh_cmd()
                    .arg(format!("rm -f -- {}", shell_quote(&tmp)))
                    .output();
                return Err(StorageError::Io {
                    path: full,
                    source: io::Error::other(format!(
                        "SFTP upload content hash mismatch (expected {exp_h}, staged {actual_hash}); aborting before publish"
                    )),
                });
            }
        }

        // Phase 2: Verify staged size matches written bytes, apply mtime, then atomically publish.
        let mtime_secs = modified_ms / 1000;
        let publish_cmd = if allow_overwrite {
            format!(
                "sz=$(wc -c < {tmp}) && [ \"$sz\" -eq {written} ] && touch -d @{mtime_secs} {tmp} && mv -f -- {tmp} {dst}",
                tmp = shell_quote(&tmp),
                dst = shell_quote(&full),
            )
        } else {
            format!(
                "sz=$(wc -c < {tmp}) && [ \"$sz\" -eq {written} ] && touch -d @{mtime_secs} {tmp} && ln -- {tmp} {dst} && rm -f -- {tmp}",
                tmp = shell_quote(&tmp),
                dst = shell_quote(&full),
            )
        };
        let pub_out = self
            .ssh_cmd()
            .arg(publish_cmd)
            .output()
            .map_err(|source| StorageError::Io {
                path: full.clone(),
                source,
            })?;
        if !pub_out.status.success() {
            let _ = self
                .ssh_cmd()
                .arg(format!("rm -f -- {}", shell_quote(&tmp)))
                .output();
            let stderr = String::from_utf8_lossy(&pub_out.stderr);
            if !allow_overwrite && stderr.to_ascii_lowercase().contains("file exists") {
                return Err(StorageError::Io {
                    path: full,
                    source: io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("Destination '{relative_path}' already exists on SFTP remote"),
                    ),
                });
            }
            return Err(StorageError::Io {
                path: full,
                source: io::Error::other(format!(
                    "SFTP staged publish/size check failed: {}",
                    stderr.trim()
                )),
            });
        }
        Ok((written, actual_hash))
    }
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sftp_uri() {
        let ep = SftpEndpoint::from_uri("sftp://backup@nas.local:2222/srv/backups/docs/").unwrap();
        assert_eq!(ep.target_host, "backup@nas.local");
        assert_eq!(ep.port, 2222);
        assert_eq!(ep.remote_root, "/srv/backups/docs");
    }
}
