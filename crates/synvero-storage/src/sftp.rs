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
        }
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
        _compute_hash: bool,
    ) -> Result<BTreeMap<String, FileEntry>, StorageError> {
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
        let out = self
            .ssh_cmd()
            .arg(format!("cat -- {}", shell_quote(&full)))
            .output()
            .map_err(|source| StorageError::Io {
                path: full.clone(),
                source,
            })?;
        if !out.status.success() {
            return Err(StorageError::NotFound(full));
        }
        Ok((Box::new(Cursor::new(out.stdout)), Utc::now().timestamp_millis()))
    }

    fn write_atomic(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        modified_ms: i64,
    ) -> Result<u64, StorageError> {
        let full = self.remote_path(relative_path)?;
        let parent = full.rsplit_once('/').map(|(p, _)| p).unwrap_or("/");
        let tmp = format!("{full}.synvero.tmp");
        let mtime_secs = modified_ms / 1000;
        let remote_cmd = format!(
            "mkdir -p {} && cat > {} && touch -d @{} {} && mv -f {} {}",
            shell_quote(parent),
            shell_quote(&tmp),
            mtime_secs,
            shell_quote(&tmp),
            shell_quote(&tmp),
            shell_quote(&full)
        );
        let mut child = self
            .ssh_cmd()
            .arg(remote_cmd)
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|source| StorageError::Io {
                path: full.clone(),
                source,
            })?;

        let mut written = 0u64;
        if let Some(mut stdin) = child.stdin.take() {
            written = io::copy(reader, &mut stdin).map_err(|source| StorageError::Io {
                path: full.clone(),
                source,
            })?;
            stdin.flush().map_err(|source| StorageError::Io {
                path: full.clone(),
                source,
            })?;
        }
        let out = child.wait_with_output().map_err(|source| StorageError::Io {
            path: full.clone(),
            source,
        })?;
        if !out.status.success() {
            return Err(StorageError::Io {
                path: full,
                source: io::Error::other(String::from_utf8_lossy(&out.stderr).to_string()),
            });
        }
        Ok(written)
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
