use thiserror::Error;

#[derive(Debug, Error)]
pub enum SecretError {
    #[error("credential store error: {0}")]
    Store(String),
}

/// Identifies which credential backend is active on this platform (P2-01).
pub fn secret_store_backend_name() -> &'static str {
    #[cfg(windows)]
    {
        "windows_credential_manager"
    }
    #[cfg(not(windows))]
    {
        "session_memory_only"
    }
}

/// Returns `true` when stored secrets survive process restarts across UI and daemon (P2-01).
pub fn is_persistent_secret_store() -> bool {
    cfg!(windows)
}

#[cfg(windows)]
const SERVICE_NAME: &str = "Synvero";

/// Stores a secret (such as Gotify app token or SMTP password) in Windows Credential Manager.
/// Never persisted in `config.toml` or SQLite.
#[cfg(windows)]
pub fn set_secret(key: &str, value: &str) -> Result<(), SecretError> {
    let entry = keyring::Entry::new(SERVICE_NAME, key).map_err(|e| SecretError::Store(e.to_string()))?;
    if value.is_empty() {
        let _ = entry.delete_credential();
    } else {
        entry
            .set_password(value)
            .map_err(|e| SecretError::Store(e.to_string()))?;
    }
    Ok(())
}

#[cfg(windows)]
pub fn get_secret(key: &str) -> Option<String> {
    let entry = keyring::Entry::new(SERVICE_NAME, key).ok()?;
    entry.get_password().ok().filter(|s| !s.is_empty())
}

#[cfg(not(windows))]
mod memory_fallback {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    static STORE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

    pub fn set(key: &str, value: &str) {
        let map = STORE.get_or_init(|| Mutex::new(HashMap::new()));
        let mut guard = map.lock().unwrap();
        if value.is_empty() {
            guard.remove(key);
        } else {
            guard.insert(key.to_string(), value.to_string());
        }
    }

    pub fn get(key: &str) -> Option<String> {
        let map = STORE.get_or_init(|| Mutex::new(HashMap::new()));
        map.lock().unwrap().get(key).cloned()
    }
}

#[cfg(not(windows))]
pub fn set_secret(key: &str, value: &str) -> Result<(), SecretError> {
    memory_fallback::set(key, value);
    Ok(())
}

#[cfg(not(windows))]
pub fn get_secret(key: &str) -> Option<String> {
    memory_fallback::get(key)
}
