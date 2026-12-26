use std::env;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum AutostartError {
    #[error("could not determine current executable path: {0}")]
    ExePath(std::io::Error),
    #[error("failed to update autostart entry: {0}")]
    Platform(String),
}

/// Configures OS login autostart for the current user (no admin privileges required).
///
/// - Windows: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Synvero`
/// - Linux: `~/.config/autostart/synvero.desktop`
pub fn sync_autostart(enabled: bool, minimized: bool) -> Result<(), AutostartError> {
    sync_autostart_with_daemon(enabled, minimized, false)
}

/// Same as `sync_autostart`, but when `prefer_daemon` is true and a sibling
/// `synvero-daemon` binary exists, registers the lightweight headless daemon directly.
pub fn sync_autostart_with_daemon(
    enabled: bool,
    minimized: bool,
    prefer_daemon: bool,
) -> Result<(), AutostartError> {
    let current = env::current_exe().map_err(AutostartError::ExePath)?;
    if prefer_daemon {
        if let Some(dir) = current.parent() {
            let daemon_name = if cfg!(windows) {
                "synvero-daemon.exe"
            } else {
                "synvero-daemon"
            };
            let candidate = dir.join(daemon_name);
            if candidate.exists() {
                return sync_autostart_for_exe(&candidate, enabled, false);
            }
        }
    }
    sync_autostart_for_exe(&current, enabled, minimized)
}

#[cfg(windows)]
fn sync_autostart_for_exe(
    exe: &std::path::Path,
    enabled: bool,
    minimized: bool,
) -> Result<(), AutostartError> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .map_err(|e| AutostartError::Platform(e.to_string()))?;

    if enabled {
        let mut cmd = format!("\"{}\"", exe.display());
        if minimized {
            cmd.push_str(" --minimized");
        }
        key.set_value("Synvero", &cmd)
            .map_err(|e| AutostartError::Platform(e.to_string()))?;
    } else {
        match key.delete_value("Synvero") {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(AutostartError::Platform(err.to_string())),
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn sync_autostart_for_exe(
    exe: &std::path::Path,
    enabled: bool,
    minimized: bool,
) -> Result<(), AutostartError> {
    use std::fs;
    use std::path::PathBuf;

    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or_else(|| AutostartError::Platform("HOME not set".to_string()))?;
    let autostart_dir = base.join("autostart");
    let desktop_file = autostart_dir.join("synvero.desktop");

    if enabled {
        fs::create_dir_all(&autostart_dir)
            .map_err(|e| AutostartError::Platform(e.to_string()))?;
        let args = if minimized { " --minimized" } else { "" };
        let content = format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=Synvero\n\
             Comment=Reliable file synchronization\n\
             Exec=\"{}\"{}\n\
             Terminal=false\n\
             X-GNOME-Autostart-enabled=true\n",
            exe.display(),
            args
        );
        fs::write(&desktop_file, content).map_err(|e| AutostartError::Platform(e.to_string()))?;
    } else if desktop_file.exists() {
        fs::remove_file(&desktop_file).map_err(|e| AutostartError::Platform(e.to_string()))?;
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn sync_autostart_for_exe(
    _exe: &std::path::Path,
    _enabled: bool,
    _minimized: bool,
) -> Result<(), AutostartError> {
    Ok(())
}
