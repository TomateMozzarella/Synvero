pub mod endpoint;
pub mod local;
pub mod mock;
pub mod sftp;
pub mod webdav;

pub use endpoint::{Endpoint, StorageError, TargetMarker};
pub use local::LocalEndpoint;
pub use mock::MockEndpoint;
pub use sftp::SftpEndpoint;
pub use webdav::WebDavEndpoint;

/// Opens a local, SMB/UNC, WebDAV (`webdav://`/`webdavs://`/`http(s)://`), or SFTP (`sftp://`) endpoint.
pub fn open_endpoint(
    raw_path: &str,
    symlink_policy: synvero_core::SymlinkPolicy,
) -> Result<Box<dyn Endpoint>, StorageError> {
    let trimmed = raw_path.trim();
    if trimmed.starts_with("webdav://")
        || trimmed.starts_with("webdavs://")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
    {
        return Ok(Box::new(WebDavEndpoint::from_uri(trimmed)));
    }
    if trimmed.starts_with("sftp://") {
        return Ok(Box::new(SftpEndpoint::from_uri(trimmed)?));
    }
    Ok(Box::new(
        LocalEndpoint::new(trimmed).with_symlink_policy(symlink_policy),
    ))
}
