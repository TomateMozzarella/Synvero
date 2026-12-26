use std::collections::BTreeMap;
use std::io::{self, Cursor, Read};
use std::time::Duration;

use chrono::{DateTime, Utc};
use synvero_core::{
    is_internal_artifact, normalize_relative_path, DeletionPolicy, FileEntry, PathFilter,
    ProbeStatus, TARGET_MARKER_FILENAME,
};

use crate::endpoint::{Endpoint, StorageError, TargetMarker};

/// Pure-Rust WebDAV storage endpoint (`webdav://`, `webdavs://`, `http://`, `https://`)
/// compatible with Nextcloud, OwnCloud, Synology, and standard RFC 4918 WebDAV servers.
#[derive(Debug, Clone)]
pub struct WebDavEndpoint {
    base_url: String,
    auth_header: Option<String>,
}

impl WebDavEndpoint {
    pub fn from_uri(raw: &str) -> Self {
        Self::from_uri_with_password(raw, None)
    }

    pub fn from_uri_with_password(raw: &str, secret_password: Option<&str>) -> Self {
        let trimmed = raw.trim().trim_end_matches('/');
        let normalized = if let Some(rest) = trimmed.strip_prefix("webdavs://") {
            format!("https://{rest}")
        } else if let Some(rest) = trimmed.strip_prefix("webdav://") {
            format!("http://{rest}")
        } else {
            trimmed.to_string()
        };

        let (base_url, auth_header) = extract_basic_auth(&normalized, secret_password);
        Self {
            base_url,
            auth_header,
        }
    }

    fn agent(&self) -> ureq::Agent {
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(30))
            .build()
    }

    fn req(&self, method: &str, url: &str) -> ureq::Request {
        let mut r = self.agent().request(method, url);
        if let Some(ref auth) = self.auth_header {
            r = r.set("Authorization", auth);
        }
        r
    }

    fn url_for(&self, relative_path: &str) -> Result<String, StorageError> {
        let norm = normalize_relative_path(relative_path)?;
        let encoded = norm
            .split('/')
            .map(pct_encode_segment)
            .collect::<Vec<_>>()
            .join("/");
        Ok(format!("{}/{encoded}", self.base_url))
    }

    fn ensure_parent_dirs(&self, relative_path: &str) -> Result<(), StorageError> {
        let norm = normalize_relative_path(relative_path)?;
        let parts: Vec<&str> = norm.split('/').collect();
        if parts.len() <= 1 {
            return Ok(());
        }
        let mut current = self.base_url.clone();
        for seg in &parts[..parts.len() - 1] {
            current.push('/');
            current.push_str(&pct_encode_segment(seg));
            let _ = self.req("MKCOL", &current).call();
        }
        Ok(())
    }

    fn read_marker(&self) -> Result<Option<TargetMarker>, StorageError> {
        let url = self.url_for(TARGET_MARKER_FILENAME)?;
        match self.req("GET", &url).call() {
            Ok(resp) => {
                let text = resp.into_string().map_err(|e| StorageError::Io {
                    path: url,
                    source: io::Error::other(e.to_string()),
                })?;
                let marker: TargetMarker = serde_json::from_str(&text)?;
                Ok(Some(marker))
            }
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(e) => Err(StorageError::Io {
                path: url,
                source: io::Error::other(e.to_string()),
            }),
        }
    }

    fn propfind_recursive(
        &self,
        rel_dir: &str,
        filter: &PathFilter,
        compute_hash: bool,
        out: &mut BTreeMap<String, FileEntry>,
    ) -> Result<(), StorageError> {
        let url = if rel_dir.is_empty() {
            format!("{}/", self.base_url)
        } else {
            format!("{}/", self.url_for(rel_dir)?)
        };

        let resp = self
            .req("PROPFIND", &url)
            .set("Depth", "1")
            .set("Content-Type", "application/xml; charset=utf-8")
            .send_string(
                r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:">
  <d:prop>
    <d:resourcetype/>
    <d:getcontentlength/>
    <d:getlastmodified/>
  </d:prop>
</d:propfind>"#,
            )
            .map_err(|e| StorageError::Io {
                path: url.clone(),
                source: io::Error::other(e.to_string()),
            })?;

        let xml = resp.into_string().map_err(|e| StorageError::Io {
            path: url,
            source: io::Error::other(e.to_string()),
        })?;

        let base_path = url_path_only(&self.base_url);
        for item in parse_propfind_responses(&xml) {
            let decoded_href = pct_decode(&item.href);
            let rel_raw = decoded_href
                .strip_prefix(&base_path)
                .unwrap_or(&decoded_href)
                .trim_matches('/');
            if rel_raw.is_empty() || rel_raw == rel_dir {
                continue;
            }
            let normalized = match normalize_relative_path(rel_raw) {
                Ok(n) => n,
                Err(_) => continue,
            };
            if is_internal_artifact(&normalized) {
                continue;
            }
            if item.is_collection {
                self.propfind_recursive(&normalized, filter, compute_hash, out)?;
            } else if filter.allows(&normalized) {
                let hash = if compute_hash {
                    let (mut reader, _) = self.open_read(&normalized)?;
                    let mut hasher = blake3::Hasher::new();
                    io::copy(&mut reader, &mut hasher).map_err(|source| StorageError::Io {
                        path: normalized.clone(),
                        source,
                    })?;
                    Some(hasher.finalize().to_hex().to_string())
                } else {
                    None
                };
                out.insert(
                    normalized.clone(),
                    FileEntry {
                        relative_path: normalized,
                        size: item.size,
                        modified_ms: item.modified_ms,
                        hash,
                    },
                );
            }
        }
        Ok(())
    }
}

impl Endpoint for WebDavEndpoint {
    fn probe(&self, expected_marker_id: Option<&str>, require_marker: bool) -> ProbeStatus {
        let probe_url = format!("{}/", self.base_url);
        match self.req("PROPFIND", &probe_url).set("Depth", "0").call() {
            Ok(_) => {}
            Err(err) => {
                return ProbeStatus::TargetUnavailable {
                    reason: format!("WebDAV endpoint '{}' unreachable: {err}", self.base_url),
                };
            }
        }

        let actual_marker = match self.read_marker() {
            Ok(m) => m.map(|x| x.marker_id),
            Err(err) => {
                return ProbeStatus::TargetUnavailable {
                    reason: format!("WebDAV marker read failed: {err}"),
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
        let mut out = BTreeMap::new();
        self.propfind_recursive("", filter, compute_hash, &mut out)?;
        Ok(out)
    }

    fn open_read(&self, relative_path: &str) -> Result<(Box<dyn Read + Send>, i64), StorageError> {
        let url = self.url_for(relative_path)?;
        let resp = self.req("GET", &url).call().map_err(|e| StorageError::Io {
            path: url.clone(),
            source: io::Error::other(e.to_string()),
        })?;
        let modified_ms = resp
            .header("Last-Modified")
            .and_then(|v| DateTime::parse_from_rfc2822(v).ok())
            .map(|dt| dt.timestamp_millis())
            .unwrap_or_else(|| Utc::now().timestamp_millis());
        let mut bytes = Vec::new();
        resp.into_reader()
            .read_to_end(&mut bytes)
            .map_err(|source| StorageError::Io { path: url, source })?;
        Ok((Box::new(Cursor::new(bytes)), modified_ms))
    }

    fn write_atomic(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        _modified_ms: i64,
    ) -> Result<u64, StorageError> {
        self.ensure_parent_dirs(relative_path)?;
        let url = self.url_for(relative_path)?;
        let mut buf = Vec::new();
        let written = reader
            .read_to_end(&mut buf)
            .map_err(|source| StorageError::Io {
                path: url.clone(),
                source,
            })? as u64;
        self.req("PUT", &url)
            .set("Content-Type", "application/octet-stream")
            .send_bytes(&buf)
            .map_err(|e| StorageError::Io {
                path: url,
                source: io::Error::other(e.to_string()),
            })?;
        Ok(written)
    }

    fn archive_before_overwrite(
        &self,
        _relative_path: &str,
        _policy: &DeletionPolicy,
    ) -> Result<(), StorageError> {
        Ok(())
    }

    fn delete_file(&self, relative_path: &str) -> Result<(), StorageError> {
        let url = self.url_for(relative_path)?;
        match self.req("DELETE", &url).call() {
            Ok(_) | Err(ureq::Error::Status(404, _)) => Ok(()),
            Err(e) => Err(StorageError::Io {
                path: url,
                source: io::Error::other(e.to_string()),
            }),
        }
    }

    fn rename_file(&self, from_relative: &str, to_relative: &str) -> Result<(), StorageError> {
        self.ensure_parent_dirs(to_relative)?;
        let from_url = self.url_for(from_relative)?;
        let to_url = self.url_for(to_relative)?;
        self.req("MOVE", &from_url)
            .set("Destination", &to_url)
            .set("Overwrite", "T")
            .call()
            .map_err(|e| StorageError::Io {
                path: from_url,
                source: io::Error::other(e.to_string()),
            })?;
        Ok(())
    }
}

struct DavItem {
    href: String,
    is_collection: bool,
    size: u64,
    modified_ms: i64,
}

fn parse_propfind_responses(xml: &str) -> Vec<DavItem> {
    let mut items = Vec::new();
    let lower = xml.to_ascii_lowercase();
    let mut pos = 0;
    while let Some(rel_start) = lower[pos..].find("<d:response")
        .or_else(|| lower[pos..].find("<response"))
    {
        let start = pos + rel_start;
        let end = lower[start..]
            .find("</d:response>")
            .map(|i| start + i + "</d:response>".len())
            .or_else(|| {
                lower[start..]
                    .find("</response>")
                    .map(|i| start + i + "</response>".len())
            })
            .unwrap_or(xml.len());
        let block = &xml[start..end];
        let block_l = &lower[start..end];
        pos = end;

        let href = extract_tag_text(block, block_l, "href").unwrap_or_default();
        if href.is_empty() {
            continue;
        }
        let is_collection = block_l.contains("<d:collection") || block_l.contains("<collection");
        let size = extract_tag_text(block, block_l, "getcontentlength")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let modified_ms = extract_tag_text(block, block_l, "getlastmodified")
            .and_then(|s| DateTime::parse_from_rfc2822(s.trim()).ok())
            .map(|dt| dt.timestamp_millis())
            .unwrap_or(0);

        items.push(DavItem {
            href,
            is_collection,
            size,
            modified_ms,
        });
    }
    items
}

fn extract_tag_text(orig: &str, lower: &str, tag: &str) -> Option<String> {
    for prefix in [format!("<d:{tag}"), format!("<{tag}")] {
        if let Some(start) = lower.find(&prefix) {
            let after_open = lower[start..].find('>')? + start + 1;
            let close_a = format!("</d:{tag}>");
            let close_b = format!("</{tag}>");
            let end = lower[after_open..]
                .find(&close_a)
                .or_else(|| lower[after_open..].find(&close_b))?
                + after_open;
            return Some(orig[after_open..end].trim().to_string());
        }
    }
    None
}

/// Computes a deterministic OS Credential Manager lookup key for a WebDAV URI
/// after stripping any inline password and normalizing scheme/trailing slashes.
pub fn webdav_secret_key(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    let normalized = if let Some(rest) = trimmed.strip_prefix("webdavs://") {
        format!("https://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("webdav://") {
        format!("http://{rest}")
    } else {
        trimmed.to_string()
    };

    let canonical = if let Some(scheme_idx) = normalized.find("://") {
        let scheme = &normalized[..scheme_idx + 3];
        let rest = &normalized[scheme_idx + 3..];
        let slash_idx = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..slash_idx];
        let path = &rest[slash_idx..];
        if let Some(at_idx) = authority.rfind('@') {
            let user_part = &authority[..at_idx];
            let user = user_part.split(':').next().unwrap_or(user_part);
            let host = authority[at_idx + 1..].to_ascii_lowercase();
            format!("{scheme}{user}@{host}{path}")
        } else {
            format!("{scheme}{}{path}", authority.to_ascii_lowercase())
        }
    } else {
        normalized.to_ascii_lowercase()
    };

    let digest = blake3::hash(canonical.as_bytes()).to_hex();
    format!("webdav:{}", &digest[..32])
}

fn extract_basic_auth(url: &str, secret_password: Option<&str>) -> (String, Option<String>) {
    let Some(scheme_idx) = url.find("://") else {
        return (url.to_string(), None);
    };
    let scheme = &url[..scheme_idx + 3];
    let rest = &url[scheme_idx + 3..];
    let slash_idx = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..slash_idx];
    let path = &rest[slash_idx..];
    if let Some(at_idx) = authority.rfind('@') {
        let creds = &authority[..at_idx];
        let host = &authority[at_idx + 1..];
        let full_creds = if creds.contains(':') {
            creds.to_string()
        } else if let Some(pw) = secret_password.filter(|p| !p.is_empty()) {
            format!("{creds}:{pw}")
        } else {
            creds.to_string()
        };
        let auth = format!("Basic {}", base64_encode(full_creds.as_bytes()));
        (format!("{scheme}{host}{path}"), Some(auth))
    } else if let Some(pw) = secret_password.filter(|p| !p.is_empty() && p.contains(':')) {
        let auth = format!("Basic {}", base64_encode(pw.as_bytes()));
        (url.to_string(), Some(auth))
    } else {
        (url.to_string(), None)
    }
}

fn url_path_only(url: &str) -> String {
    if let Some(idx) = url.find("://") {
        let rest = &url[idx + 3..];
        if let Some(slash) = rest.find('/') {
            return rest[slash..].to_string();
        }
    }
    "/".to_string()
}

fn pct_encode_segment(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    for b in seg.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn pct_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_webdav_uri_and_basic_auth() {
        let ep = WebDavEndpoint::from_uri(
            "webdavs://alice:secret@nas.local/remote.php/dav/files/alice/",
        );
        assert_eq!(ep.base_url, "https://nas.local/remote.php/dav/files/alice");
        assert!(ep.auth_header.as_deref().unwrap().starts_with("Basic "));
    }

    #[test]
    fn combines_password_free_uri_with_credential_manager_secret() {
        let ep = WebDavEndpoint::from_uri_with_password(
            "webdavs://alice@nas.local/remote.php/dav/files/alice/",
            Some("vault-pass"),
        );
        assert_eq!(ep.base_url, "https://nas.local/remote.php/dav/files/alice");
        assert_eq!(
            ep.auth_header.as_deref(),
            Some("Basic YWxpY2U6dmF1bHQtcGFzcw==")
        );
        assert_eq!(
            webdav_secret_key("webdavs://alice@NAS.local/remote.php/dav/files/alice/"),
            webdav_secret_key("https://alice:old@nas.local/remote.php/dav/files/alice")
        );
    }
}
