pub mod endpoint;
pub mod local;
pub mod mock;
pub mod sftp;
pub mod webdav;

pub use endpoint::{Endpoint, EndpointCapabilities, StorageError, TargetMarker};
pub use local::LocalEndpoint;
pub use mock::MockEndpoint;
pub use sftp::SftpEndpoint;
pub use webdav::{webdav_secret_key, WebDavEndpoint};

/// Returns true if `raw_path` refers to a WebDAV/HTTP(S) remote endpoint.
pub fn is_webdav_uri(raw_path: &str) -> bool {
    let trimmed = raw_path.trim();
    trimmed.starts_with("webdav://")
        || trimmed.starts_with("webdavs://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
}

/// Opens a local, SMB/UNC, WebDAV (`webdav://`/`webdavs://`/`http(s)://`), or SFTP (`sftp://`) endpoint.
pub fn open_endpoint(
    raw_path: &str,
    symlink_policy: synvero_core::SymlinkPolicy,
) -> Result<Box<dyn Endpoint>, StorageError> {
    open_endpoint_with_secret(raw_path, symlink_policy, None)
}

/// Opens an endpoint, injecting an optional WebDAV password retrieved from the OS Credential Manager.
pub fn open_endpoint_with_secret(
    raw_path: &str,
    symlink_policy: synvero_core::SymlinkPolicy,
    webdav_password: Option<&str>,
) -> Result<Box<dyn Endpoint>, StorageError> {
    let trimmed = raw_path.trim();
    if is_webdav_uri(trimmed) {
        let ep = WebDavEndpoint::from_uri_with_password(trimmed, webdav_password);
        if ep.has_insecure_credentials() {
            return Err(StorageError::Unsupported(
                "Refusing to send WebDAV credentials over unencrypted http:// or webdav://. Use https:// or webdavs:// instead.".into(),
            ));
        }
        return Ok(Box::new(ep));
    }
    if trimmed.starts_with("sftp://") {
        return Ok(Box::new(SftpEndpoint::from_uri(trimmed)?));
    }
    Ok(Box::new(
        LocalEndpoint::new(trimmed).with_symlink_policy(symlink_policy),
    ))
}

/// P1-16: Strips any inline `:password` segment from a URI (`scheme://user:pass@host/path` ->
/// `scheme://user@host/path`) so secrets are never leaked in exported configuration files.
pub fn strip_uri_password(raw: &str) -> String {
    let trimmed = raw.trim();
    let Some(scheme_idx) = trimmed.find("://") else {
        return raw.to_string();
    };
    let scheme = &trimmed[..scheme_idx + 3];
    let rest = &trimmed[scheme_idx + 3..];
    let slash_idx = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..slash_idx];
    let path = &rest[slash_idx..];
    let Some(at_idx) = authority.rfind('@') else {
        return raw.to_string();
    };
    let creds = &authority[..at_idx];
    let host = &authority[at_idx + 1..];
    let user = creds.split(':').next().unwrap_or(creds);
    format!("{scheme}{user}@{host}{path}")
}

/// N02 & N11: Resolves a configured endpoint path (expanding `%ENV%` / date macros and
/// canonicalizing local paths) into a stable identity string bound to baselines and run manifests.
pub fn resolve_endpoint_identity(raw_path: &str) -> String {
    let trimmed = raw_path.trim();
    if is_webdav_uri(trimmed) || trimmed.starts_with("sftp://") {
        return strip_uri_password(trimmed).trim_end_matches('/').to_string();
    }
    let expanded = synvero_core::expand_path_macros(trimmed);
    let path = std::path::PathBuf::from(&expanded);
    let resolved = std::fs::canonicalize(&path).unwrap_or(path);
    let s = resolved.to_string_lossy().replace('\\', "/");
    let stripped = s.strip_prefix("//?/").unwrap_or(&s);
    let clean = stripped.trim_end_matches('/');
    if cfg!(windows) {
        clean.to_ascii_lowercase()
    } else {
        clean.to_string()
    }
}
