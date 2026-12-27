pub mod backup_crypto;
pub mod browser;
pub mod daemon_client;
pub mod delta;
pub mod executor;
pub mod hooks;
pub mod notifications;
pub mod notify_ntfy;
pub mod runtime;
pub mod service;
pub mod throttle;
pub mod updater;

pub use executor::{
    execute_with_endpoints, execute_with_endpoints_progress, plan_with_endpoints, EngineError,
    ProgressCallback,
};
pub use runtime::{backoff_for_attempt, RuntimeManager};
pub use service::SynveroService;

/// Opens a local, SMB/UNC, SFTP, or WebDAV endpoint, resolving any stored WebDAV
/// password from the OS Credential Manager (never persisted in `config.toml`).
pub fn open_endpoint_resolved(
    raw_path: &str,
    symlink_policy: synvero_core::SymlinkPolicy,
) -> Result<Box<dyn synvero_storage::Endpoint>, synvero_storage::StorageError> {
    let secret = if synvero_storage::is_webdav_uri(raw_path) {
        synvero_state::get_secret(&synvero_storage::webdav_secret_key(raw_path))
    } else {
        None
    };
    synvero_storage::open_endpoint_with_secret(raw_path, symlink_policy, secret.as_deref())
}

/// Stores a WebDAV endpoint password securely in the OS Credential Manager.
pub fn save_remote_endpoint_secret(uri: &str, password: &str) -> Result<(), String> {
    if !synvero_storage::is_webdav_uri(uri) {
        return Err("Only WebDAV/HTTP(S) URIs support vault password storage".to_string());
    }
    let key = synvero_storage::webdav_secret_key(uri);
    synvero_state::set_secret(&key, password).map_err(|e| e.to_string())
}

/// Tests connectivity to a WebDAV or SFTP endpoint using an optional unsaved password
/// or the password already stored in the OS Credential Manager.
pub fn test_remote_endpoint(uri: &str, password: Option<&str>) -> Result<String, String> {
    let resolved_pw = password
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .or_else(|| {
            if synvero_storage::is_webdav_uri(uri) {
                synvero_state::get_secret(&synvero_storage::webdav_secret_key(uri))
            } else {
                None
            }
        });
    let ep = synvero_storage::open_endpoint_with_secret(
        uri,
        synvero_core::SymlinkPolicy::Ignore,
        resolved_pw.as_deref(),
    )
    .map_err(|e| e.to_string())?;

    match ep.probe(None, false) {
        synvero_core::ProbeStatus::Ready { .. } => Ok("Connected".to_string()),
        synvero_core::ProbeStatus::TargetUnavailable { reason } => Err(reason),
        synvero_core::ProbeStatus::TargetIdentityMismatch { expected, .. } => {
            Err(format!("Target identity mismatch: {expected}"))
        }
    }
}
