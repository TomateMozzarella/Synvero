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

    /// P1-16: Returns true if credentials were supplied for an unencrypted `http://`/`webdav://` URL.
    pub fn has_insecure_credentials(&self) -> bool {
        self.auth_header.is_some() && !self.base_url.to_ascii_lowercase().starts_with("https://")
    }

    fn agent(&self) -> ureq::Agent {
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(30))
            .build()
    }

    fn req(&self, method: &str, url: &str) -> ureq::Request {
        let mut r = self.agent().request(method, url);
        // P1-16: Never transmit Basic Auth credentials over unencrypted HTTP (RFC 7617 §4).
        if let Some(ref auth) = self.auth_header {
            if url.to_ascii_lowercase().starts_with("https://") {
                r = r.set("Authorization", auth);
            }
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
        visited_dirs: &mut std::collections::HashSet<String>,
        out: &mut BTreeMap<String, FileEntry>,
    ) -> Result<(), StorageError> {
        if !visited_dirs.insert(rel_dir.to_string()) {
            return Ok(());
        }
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
            path: url.clone(),
            source: io::Error::other(e.to_string()),
        })?;

        let parsed = parse_propfind_responses(&xml).map_err(|msg| StorageError::Io {
            path: url.clone(),
            source: io::Error::other(msg),
        })?;

        let base_path = url_path_only(&self.base_url);
        let decoded_base = pct_decode(&base_path);
        let base_trimmed = decoded_base.trim_matches('/');
        let expected_self = if rel_dir.is_empty() {
            base_trimmed.to_string()
        } else if base_trimmed.is_empty() {
            rel_dir.trim_matches('/').to_string()
        } else {
            format!("{base_trimmed}/{}", rel_dir.trim_matches('/'))
        };
        let mut saw_self = false;
        let mut seen_children = std::collections::HashSet::new();

        for item in parsed {
            let href_path = url_path_only(&item.href);
            let decoded_href = pct_decode(&href_path);
            let trimmed_href = decoded_href.trim_matches('/');

            // N19 & V11: Reject any PROPFIND href that does not lie inside our endpoint base path
            // (using symmetric segment decoding for both base_url and response href).
            let rel_raw = if base_trimmed.is_empty() {
                trimmed_href
            } else if trimmed_href == base_trimmed {
                ""
            } else if let Some(rest) = trimmed_href.strip_prefix(&format!("{base_trimmed}/")) {
                rest
            } else {
                return Err(StorageError::Io {
                    path: url,
                    source: io::Error::other(format!(
                        "WebDAV PROPFIND returned href '{}' outside requested base '{}'",
                        item.href, base_path
                    )),
                });
            };

            if trimmed_href == expected_self || rel_raw == rel_dir {
                // W11: Duplicate self-entries are ambiguous and rejected.
                if saw_self {
                    return Err(StorageError::Io {
                        path: url,
                        source: io::Error::other(format!(
                            "Ambiguous WebDAV PROPFIND response: duplicate self entry '{}'",
                            item.href
                        )),
                    });
                }
                // V12: The requested directory's self-entry MUST be a collection; a regular file
                // must never be mistaken for an empty directory.
                if !item.is_collection {
                    return Err(StorageError::Io {
                        path: url,
                        source: io::Error::other(format!(
                            "WebDAV PROPFIND self entry '{}' is not a collection",
                            item.href
                        )),
                    });
                }
                saw_self = true;
                continue;
            }
            if rel_raw.is_empty() {
                continue;
            }
            let normalized = match normalize_relative_path(rel_raw) {
                Ok(n) => n,
                Err(_) => continue,
            };
            // W12: Strict Depth: 1 check — every non-self entry MUST be an immediate child of `rel_dir`.
            let is_direct_child = if rel_dir.is_empty() {
                !normalized.contains('/')
            } else {
                let prefix = format!("{rel_dir}/");
                normalized
                    .strip_prefix(&prefix)
                    .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
            };
            if !is_direct_child {
                return Err(StorageError::Io {
                    path: url,
                    source: io::Error::other(format!(
                        "WebDAV Depth: 1 PROPFIND for '/{expected_self}' returned non-direct descendant '{normalized}'"
                    )),
                });
            }
            // W11: Reject duplicate entries for the same child path (e.g. conflicting sizes).
            if !seen_children.insert(normalized.clone()) {
                return Err(StorageError::Io {
                    path: url,
                    source: io::Error::other(format!(
                        "Ambiguous WebDAV PROPFIND response: duplicate entry for '{normalized}'"
                    )),
                });
            }
            if is_internal_artifact(&normalized) {
                continue;
            }
            if item.is_collection {
                self.propfind_recursive(&normalized, filter, compute_hash, visited_dirs, out)?;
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
        // N18: Per RFC 4918 §9.1, a valid Depth: 1 PROPFIND must include the requested collection
        // itself; an empty <multistatus/> without self-entry cannot prove an empty directory.
        if !saw_self {
            return Err(StorageError::Io {
                path: url,
                source: io::Error::other(format!(
                    "Incomplete WebDAV PROPFIND response: missing entry for requested collection '/{expected_self}'"
                )),
            });
        }
        Ok(())
    }

    fn write_staged_dav(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        expected_size: Option<u64>,
        expected_hash: Option<&str>,
        allow_overwrite: bool,
    ) -> Result<(u64, String), StorageError> {
        self.ensure_parent_dirs(relative_path)?;
        let url = self.url_for(relative_path)?;

        // P1-13 & V13: Stream upload into a unique sibling temp resource with bounded memory,
        // then atomically publish via WebDAV MOVE (`Overwrite: T` for updates, `Overwrite: F` for exclusive creates).
        let temp_rel = match relative_path.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/.synvero.tmp.{}", uuid::Uuid::new_v4()),
            None => format!(".synvero.tmp.{}", uuid::Uuid::new_v4()),
        };
        let temp_url = self.url_for(&temp_rel)?;

        struct CountingHashingReader<'a> {
            inner: &'a mut dyn Read,
            bytes: u64,
            hasher: blake3::Hasher,
        }
        impl Read for CountingHashingReader<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.inner.read(buf)?;
                if n > 0 {
                    self.bytes += n as u64;
                    self.hasher.update(&buf[..n]);
                }
                Ok(n)
            }
        }

        let mut counting = CountingHashingReader {
            inner: reader,
            bytes: 0,
            hasher: blake3::Hasher::new(),
        };
        let put_res = self
            .req("PUT", &temp_url)
            .set("Content-Type", "application/octet-stream")
            .send(&mut counting);
        let written = counting.bytes;
        let actual_hash = counting.hasher.finalize().to_hex().to_string();

        if let Err(e) = put_res {
            let _ = self.req("DELETE", &temp_url).call();
            return Err(StorageError::Io {
                path: url,
                source: io::Error::other(e.to_string()),
            });
        }

        // R06: Verify staged byte count against expected_size BEFORE MOVE.
        if let Some(exp) = expected_size {
            if written != exp {
                let _ = self.req("DELETE", &temp_url).call();
                return Err(StorageError::Io {
                    path: url,
                    source: io::Error::other(format!(
                        "WebDAV upload size mismatch (expected {exp} bytes, staged {written} bytes); aborting before MOVE"
                    )),
                });
            }
        }

        // W02: Verify staged BLAKE3 content hash BEFORE MOVE.
        if let Some(exp_h) = expected_hash {
            if actual_hash != exp_h {
                let _ = self.req("DELETE", &temp_url).call();
                return Err(StorageError::Io {
                    path: url,
                    source: io::Error::other(format!(
                        "WebDAV upload content hash mismatch (expected {exp_h}, staged {actual_hash}); aborting before MOVE"
                    )),
                });
            }
        }

        let overwrite_hdr = if allow_overwrite { "T" } else { "F" };
        let move_res = self
            .req("MOVE", &temp_url)
            .set("Destination", &url)
            .set("Overwrite", overwrite_hdr)
            .call();
        if let Err(e) = move_res {
            let _ = self.req("DELETE", &temp_url).call();
            if !allow_overwrite {
                if let ureq::Error::Status(412, _) = e {
                    return Err(StorageError::Io {
                        path: url,
                        source: io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            format!("Destination '{relative_path}' already exists on WebDAV server (HTTP 412)"),
                        ),
                    });
                }
            }
            return Err(StorageError::Io {
                path: url,
                source: io::Error::other(format!("WebDAV atomic MOVE failed: {e}")),
            });
        }
        Ok((written, actual_hash))
    }
}

impl Endpoint for WebDavEndpoint {
    fn capabilities(&self) -> crate::endpoint::EndpointCapabilities {
        crate::endpoint::EndpointCapabilities {
            supports_recycle_bin: false,
            supports_versioning: false,
            supports_rename: true,
            supports_content_hash: true,
            supports_set_mtime: false,
        }
    }

    fn read_existing_marker(&self) -> Result<Option<TargetMarker>, StorageError> {
        self.read_marker()
    }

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
        let mut visited_dirs = std::collections::HashSet::new();
        self.propfind_recursive("", filter, compute_hash, &mut visited_dirs, &mut out)?;
        Ok(out)
    }

    fn open_read(&self, relative_path: &str) -> Result<(Box<dyn Read + Send>, i64), StorageError> {
        let url = self.url_for(relative_path)?;
        let resp = self.req("GET", &url).call().map_err(|e| match e {
            ureq::Error::Status(404, _) => StorageError::NotFound(url.clone()),
            other => StorageError::Io {
                path: url.clone(),
                source: io::Error::other(other.to_string()),
            },
        })?;
        let modified_ms = resp
            .header("Last-Modified")
            .and_then(|v| DateTime::parse_from_rfc2822(v).ok())
            .map(|dt| dt.timestamp_millis())
            .unwrap_or_else(|| Utc::now().timestamp_millis());
        // P1-13: Stream response directly instead of buffering the entire file in RAM.
        Ok((resp.into_reader(), modified_ms))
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
        _modified_ms: i64,
        expected_size: Option<u64>,
    ) -> Result<u64, StorageError> {
        self.write_staged_dav(relative_path, reader, expected_size, None, true)
            .map(|(n, _)| n)
    }

    fn write_staged_verified(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        _modified_ms: i64,
        expected_size: Option<u64>,
        expected_hash: Option<&str>,
        allow_overwrite: bool,
    ) -> Result<(u64, String), StorageError> {
        self.write_staged_dav(
            relative_path,
            reader,
            expected_size,
            expected_hash,
            allow_overwrite,
        )
    }

    fn write_new_exclusive(
        &self,
        relative_path: &str,
        reader: &mut dyn Read,
        _modified_ms: i64,
        expected_size: Option<u64>,
    ) -> Result<u64, StorageError> {
        // V13: Publish with `Overwrite: F` so the WebDAV server atomically rejects collisions
        // (HTTP 412 Precondition Failed) instead of overwriting a file created after scan.
        self.write_staged_dav(relative_path, reader, expected_size, None, false)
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
                "WebDAV endpoint does not support archiving/versioning policy {policy:?} for '{relative_path}'."
            ))),
        }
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

    fn rename_file_exclusive(
        &self,
        from_relative: &str,
        to_relative: &str,
    ) -> Result<(), StorageError> {
        // W21: Use MOVE with `Overwrite: F` so the WebDAV server atomically rejects collisions.
        self.ensure_parent_dirs(to_relative)?;
        let from_url = self.url_for(from_relative)?;
        let to_url = self.url_for(to_relative)?;
        match self
            .req("MOVE", &from_url)
            .set("Destination", &to_url)
            .set("Overwrite", "F")
            .call()
        {
            Ok(_) => Ok(()),
            Err(ureq::Error::Status(412, _)) => Err(StorageError::Io {
                path: to_url,
                source: io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("Destination '{to_relative}' already exists on WebDAV server (HTTP 412)"),
                ),
            }),
            Err(e) => Err(StorageError::Io {
                path: from_url,
                source: io::Error::other(format!("WebDAV exclusive MOVE failed: {e}")),
            }),
        }
    }
}

struct DavItem {
    href: String,
    is_collection: bool,
    size: u64,
    modified_ms: i64,
}

fn is_dav_ns(res: quick_xml::name::ResolveResult<'_>) -> bool {
    match res {
        quick_xml::name::ResolveResult::Bound(ns) => ns.as_ref().eq_ignore_ascii_case("DAV:"),
        quick_xml::name::ResolveResult::Unbound => true,
        quick_xml::name::ResolveResult::Unknown(_) => false,
    }
}

fn parse_http_status_code(status_line: &str) -> Option<u16> {
    let mut parts = status_line.split_whitespace();
    let proto = parts.next()?;
    if !proto.to_ascii_uppercase().starts_with("HTTP/") {
        return None;
    }
    parts.next()?.parse::<u16>().ok()
}

/// Strict RFC 4918 namespace-aware PROPFIND XML parser (P0-10).
/// Rejects malformed/truncated XML, missing `<multistatus>`, and non-2xx response statuses
/// so an incomplete WebDAV listing can NEVER be misinterpreted as an empty directory.
fn parse_propfind_responses(xml: &str) -> Result<Vec<DavItem>, String> {
    use quick_xml::events::Event;
    use quick_xml::NsReader;

    let mut reader = NsReader::from_str(xml);
    reader.config_mut().trim_text(true);
    reader.config_mut().check_end_names = true;

    let mut buf = Vec::new();
    let mut saw_multistatus = false;
    let mut closed_multistatus = false;
    let mut items = Vec::new();

    let mut in_response = false;
    let mut cur_href = String::new();
    let mut cur_resp_status: Option<u16> = None;
    let mut cur_has_ok_propstat = false;
    let mut cur_is_collection = false;
    let mut cur_size: u64 = 0;
    let mut cur_modified_ms: i64 = 0;

    let mut in_propstat = false;
    let mut ps_status: Option<u16> = None;
    let mut ps_is_collection = false;
    let mut ps_size: Option<u64> = None;
    let mut ps_modified_ms: Option<i64> = None;
    let mut in_resourcetype = false;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum TextField {
        None,
        Href,
        RespStatus,
        PropstatStatus,
        ContentLength,
        LastModified,
    }
    let mut text_field = TextField::None;
    let mut text_acc = String::new();

    loop {
        match reader.read_resolved_event_into(&mut buf) {
            Ok((ns, Event::Start(e))) => {
                if is_dav_ns(ns) {
                    let local = e.local_name();
                    let name = local.as_ref();
                    if name.eq_ignore_ascii_case("multistatus") {
                        saw_multistatus = true;
                    } else if name.eq_ignore_ascii_case("response") {
                        in_response = true;
                        cur_href.clear();
                        cur_resp_status = None;
                        cur_has_ok_propstat = false;
                        cur_is_collection = false;
                        cur_size = 0;
                        cur_modified_ms = 0;
                    } else if in_response && name.eq_ignore_ascii_case("propstat") {
                        in_propstat = true;
                        ps_status = None;
                        ps_is_collection = false;
                        ps_size = None;
                        ps_modified_ms = None;
                    } else if in_propstat && name.eq_ignore_ascii_case("resourcetype") {
                        in_resourcetype = true;
                    } else if in_resourcetype && name.eq_ignore_ascii_case("collection") {
                        ps_is_collection = true;
                    } else if in_response && !in_propstat && name.eq_ignore_ascii_case("href") {
                        text_field = TextField::Href;
                        text_acc.clear();
                    } else if in_response && !in_propstat && name.eq_ignore_ascii_case("status") {
                        text_field = TextField::RespStatus;
                        text_acc.clear();
                    } else if in_propstat && name.eq_ignore_ascii_case("status") {
                        text_field = TextField::PropstatStatus;
                        text_acc.clear();
                    } else if in_propstat && name.eq_ignore_ascii_case("getcontentlength") {
                        text_field = TextField::ContentLength;
                        text_acc.clear();
                    } else if in_propstat && name.eq_ignore_ascii_case("getlastmodified") {
                        text_field = TextField::LastModified;
                        text_acc.clear();
                    }
                }
            }
            Ok((ns, Event::Empty(e))) => {
                if is_dav_ns(ns) {
                    let local = e.local_name();
                    let name = local.as_ref();
                    if name.eq_ignore_ascii_case("multistatus") {
                        saw_multistatus = true;
                        closed_multistatus = true;
                    } else if in_resourcetype && name.eq_ignore_ascii_case("collection") {
                        ps_is_collection = true;
                    }
                }
            }
            Ok((_, Event::Text(e))) => {
                if text_field != TextField::None {
                    text_acc.push_str(e.as_ref());
                }
            }
            Ok((_, Event::GeneralRef(e))) => {
                if text_field != TextField::None {
                    if let Ok(Some(ch)) = e.resolve_char_ref() {
                        text_acc.push(ch);
                    } else {
                        match e.as_ref() {
                            "amp" => text_acc.push('&'),
                            "lt" => text_acc.push('<'),
                            "gt" => text_acc.push('>'),
                            "quot" => text_acc.push('"'),
                            "apos" => text_acc.push('\''),
                            other => {
                                text_acc.push('&');
                                text_acc.push_str(other);
                                text_acc.push(';');
                            }
                        }
                    }
                }
            }
            Ok((ns, Event::End(e))) => {
                if is_dav_ns(ns) {
                    let local = e.local_name();
                    let name = local.as_ref();
                    match text_field {
                        TextField::Href if name.eq_ignore_ascii_case("href") => {
                            cur_href = text_acc.trim().to_string();
                            text_field = TextField::None;
                        }
                        TextField::RespStatus if name.eq_ignore_ascii_case("status") => {
                            cur_resp_status = parse_http_status_code(text_acc.trim());
                            text_field = TextField::None;
                        }
                        TextField::PropstatStatus if name.eq_ignore_ascii_case("status") => {
                            ps_status = parse_http_status_code(text_acc.trim());
                            text_field = TextField::None;
                        }
                        TextField::ContentLength if name.eq_ignore_ascii_case("getcontentlength") => {
                            ps_size = text_acc.trim().parse::<u64>().ok();
                            text_field = TextField::None;
                        }
                        TextField::LastModified if name.eq_ignore_ascii_case("getlastmodified") => {
                            ps_modified_ms = DateTime::parse_from_rfc2822(text_acc.trim())
                                .ok()
                                .map(|dt| dt.timestamp_millis());
                            text_field = TextField::None;
                        }
                        _ => {}
                    }

                    if name.eq_ignore_ascii_case("resourcetype") {
                        in_resourcetype = false;
                    } else if name.eq_ignore_ascii_case("propstat") {
                        in_propstat = false;
                        if ps_status.is_some_and(|code| (200..300).contains(&code)) {
                            cur_has_ok_propstat = true;
                            if ps_is_collection {
                                cur_is_collection = true;
                            }
                            if let Some(sz) = ps_size {
                                cur_size = sz;
                            }
                            if let Some(ms) = ps_modified_ms {
                                cur_modified_ms = ms;
                            }
                        }
                    } else if name.eq_ignore_ascii_case("response") {
                        in_response = false;
                        if let Some(code) = cur_resp_status {
                            if !(200..300).contains(&code) {
                                return Err(format!(
                                    "WebDAV PROPFIND entry '{}' returned HTTP status {code}",
                                    cur_href
                                ));
                            }
                        } else if !cur_has_ok_propstat {
                            return Err(format!(
                                "WebDAV PROPFIND entry '{}' had no successful (2xx) propstat",
                                cur_href
                            ));
                        }
                        if cur_href.is_empty() {
                            return Err("WebDAV PROPFIND <response> missing <href>".to_string());
                        }
                        items.push(DavItem {
                            href: cur_href.clone(),
                            is_collection: cur_is_collection,
                            size: cur_size,
                            modified_ms: cur_modified_ms,
                        });
                    } else if name.eq_ignore_ascii_case("multistatus") {
                        closed_multistatus = true;
                    }
                }
            }
            Ok((_, Event::Eof)) => break,
            Err(err) => return Err(format!("Malformed or truncated WebDAV XML: {err}")),
            _ => {}
        }
        buf.clear();
    }

    if !saw_multistatus || !closed_multistatus || in_response || in_propstat {
        return Err("Incomplete or invalid WebDAV <multistatus> XML response".to_string());
    }

    Ok(items)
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
    let without_frag = url.split('#').next().unwrap_or(url);
    let without_query = without_frag.split('?').next().unwrap_or(without_frag);
    if let Some(idx) = without_query.find("://") {
        let rest = &without_query[idx + 3..];
        if let Some(slash) = rest.find('/') {
            return rest[slash..].to_string();
        }
        return "/".to_string();
    }
    if without_query.starts_with('/') {
        return without_query.to_string();
    }
    format!("/{without_query}")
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

    #[test]
    fn p0_10_parses_arbitrary_dav_prefixes_and_rejects_partial_or_truncated_xml() {
        let valid_ns0 = r#"<?xml version="1.0" encoding="utf-8"?>
<ns0:multistatus xmlns:ns0="DAV:">
  <ns0:response>
    <ns0:href>/dav/docs/a&amp;b.txt</ns0:href>
    <ns0:propstat>
      <ns0:prop>
        <ns0:resourcetype/>
        <ns0:getcontentlength>42</ns0:getcontentlength>
      </ns0:prop>
      <ns0:status>HTTP/1.1 200 OK</ns0:status>
    </ns0:propstat>
  </ns0:response>
</ns0:multistatus>"#;

        let items = parse_propfind_responses(valid_ns0).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].href, "/dav/docs/a&b.txt");
        assert_eq!(items[0].size, 42);
        assert!(!items[0].is_collection);

        // Truncated XML must fail instead of returning an empty listing:
        let truncated = r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/dav/a.txt</d:href>"#;
        assert!(parse_propfind_responses(truncated).is_err());

        // Non-2xx response must fail:
        let error_resp = r#"<d:multistatus xmlns:d="DAV:">
  <d:response>
    <d:href>/dav/secret.txt</d:href>
    <d:propstat>
      <d:prop/>
      <d:status>HTTP/1.1 403 Forbidden</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;
        assert!(parse_propfind_responses(error_resp).is_err());
    }

    #[test]
    fn p1_16_rejects_plaintext_http_basic_auth_and_strips_uri_passwords() {
        let insecure = WebDavEndpoint::from_uri("webdav://alice:secret@nas.local/dav");
        assert!(insecure.has_insecure_credentials());
        assert!(
            crate::open_endpoint_with_secret(
                "webdav://alice:secret@nas.local/dav",
                synvero_core::SymlinkPolicy::Ignore,
                None
            )
            .is_err(),
            "plaintext webdav:// with credentials must be rejected"
        );
        assert!(
            crate::open_endpoint_with_secret(
                "http://alice@nas.local/dav",
                synvero_core::SymlinkPolicy::Ignore,
                Some("vault-pw")
            )
            .is_err(),
            "plaintext http:// with vault password must be rejected"
        );

        let secure = WebDavEndpoint::from_uri("webdavs://alice:secret@nas.local/dav");
        assert!(!secure.has_insecure_credentials());

        assert_eq!(
            crate::strip_uri_password("webdavs://alice:supersecret@nas.local/dav"),
            "webdavs://alice@nas.local/dav"
        );
        assert_eq!(
            crate::strip_uri_password("sftp://bob:p@ss@host.lan:2222/backup"),
            "sftp://bob@host.lan:2222/backup"
        );
        assert_eq!(
            crate::strip_uri_password(r"C:\Users\demo\Documents"),
            r"C:\Users\demo\Documents"
        );
    }
}
