use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use synvero_core::DaemonStatus;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonInfoFile {
    pub port: u16,
    pub token: String,
    pub pid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonRequest {
    pub token: String,
    pub command: String,
    #[serde(default)]
    pub paused: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DaemonResponse {
    Ok,
    Status(DaemonStatus),
    Error { message: String },
}

pub fn daemon_info_path(data_dir: &Path) -> PathBuf {
    data_dir.join("daemon.json")
}

fn read_info(data_dir: &Path) -> Option<DaemonInfoFile> {
    let raw = fs::read_to_string(daemon_info_path(data_dir)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn send_request(
    data_dir: &Path,
    command: &str,
    paused: Option<bool>,
) -> Result<DaemonResponse, String> {
    let info = read_info(data_dir).ok_or_else(|| "Daemon is not running".to_string())?;
    let addr = format!("127.0.0.1:{}", info.port);
    let mut stream = TcpStream::connect_timeout(
        &addr.parse().map_err(|e| format!("{e}"))?,
        Duration::from_millis(450),
    )
    .map_err(|e| format!("Daemon unreachable: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let req = DaemonRequest {
        token: info.token,
        command: command.to_string(),
        paused,
    };
    let mut payload = serde_json::to_string(&req).map_err(|e| format!("{e}"))?;
    payload.push('\n');
    stream
        .write_all(payload.as_bytes())
        .map_err(|e| format!("Daemon write failed: {e}"))?;
    let _ = stream.flush();

    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    reader
        .read_line(&mut line)
        .map_err(|e| format!("Daemon read failed: {e}"))?;
    serde_json::from_str(line.trim()).map_err(|e| format!("Invalid daemon response: {e}"))
}

pub fn query_daemon_status(data_dir: &Path) -> DaemonStatus {
    match send_request(data_dir, "status", None) {
        Ok(DaemonResponse::Status(status)) => status,
        _ => DaemonStatus::default(),
    }
}

pub fn notify_daemon_reload(data_dir: &Path) {
    let _ = send_request(data_dir, "reload_jobs", None);
}

pub fn set_daemon_paused(data_dir: &Path, paused: bool) -> Result<(), String> {
    send_request(data_dir, "set_paused", Some(paused)).map(|_| ())
}

pub fn stop_daemon(data_dir: &Path) -> Result<(), String> {
    let res = send_request(data_dir, "shutdown", None);
    let _ = fs::remove_file(daemon_info_path(data_dir));
    res.map(|_| ())
}

/// Locates `synvero-daemon` next to the current executable (or in PATH) and spawns it detached.
pub fn start_daemon(data_dir: &Path) -> Result<DaemonStatus, String> {
    let current = query_daemon_status(data_dir);
    if current.running {
        return Ok(current);
    }

    let bin_name = if cfg!(windows) {
        "synvero-daemon.exe"
    } else {
        "synvero-daemon"
    };

    let exe_path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join(bin_name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(bin_name));

    let mut cmd = Command::new(&exe_path);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    }

    cmd.spawn().map_err(|err| {
        format!(
            "Failed to launch '{}' (ensure synvero-daemon is installed alongside Synvero): {err}",
            exe_path.display()
        )
    })?;

    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(120));
        let status = query_daemon_status(data_dir);
        if status.running {
            return Ok(status);
        }
    }

    Err("synvero-daemon started but did not respond on local IPC within 2.5s".to_string())
}
