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
        return Ok(Box::new(WebDavEndpoint::from_uri_with_password(
            trimmed,
            webdav_password,
        )));
    }
    if trimmed.starts_with("sftp://") {
        return Ok(Box::new(SftpEndpoint::from_uri(trimmed)?));
    }
    Ok(Box::new(
        LocalEndpoint::new(trimmed).with_symlink_policy(symlink_policy),
    ))
}
