#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod tray;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use synvero_core::DaemonStatus;
use synvero_engine::daemon_client::{
    daemon_info_path, DaemonInfoFile, DaemonRequest, DaemonResponse,
};
use synvero_engine::{RuntimeManager, SynveroService};
use uuid::Uuid;

fn main() {
    let service =
        Arc::new(SynveroService::open_default().expect("failed to initialize SynveroService"));
    let _log_guard = synvero_state::init_logging_and_crash_hook(
        &service.paths().logs_dir,
        env!("CARGO_PKG_VERSION"),
    );

    let data_dir = service.paths().data_dir.clone();
    let info_path = daemon_info_path(&data_dir);

    // Avoid spawning a duplicate daemon if one is already alive and responding.
    if synvero_engine::daemon_client::query_daemon_status(&data_dir).running {
        tracing::info!("synvero-daemon is already running; exiting duplicate instance");
        return;
    }

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind daemon local IPC socket");
    listener
        .set_nonblocking(true)
        .expect("set daemon listener nonblocking");
    let port = listener.local_addr().expect("daemon local addr").port();
    let token = Uuid::new_v4().to_string();
    let pid = std::process::id();

    let info = DaemonInfoFile {
        port,
        token: token.clone(),
        pid,
    };
    if let Ok(json) = serde_json::to_vec_pretty(&info) {
        let _ = fs::write(&info_path, json);
    }

    let runtime = Arc::new(RuntimeManager::new(Arc::clone(&service)));
    runtime.reload_jobs();

    let started_at = Instant::now();
    let shutdown = Arc::new(AtomicBool::new(false));
    tray::spawn_daemon_tray(Arc::clone(&runtime), Arc::clone(&shutdown));
    tracing::info!(pid, port, "synvero-daemon started headlessly");

    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                handle_client(
                    stream,
                    &token,
                    pid,
                    started_at,
                    &runtime,
                    &shutdown,
                    &info_path,
                );
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(120));
            }
            Err(err) => {
                tracing::warn!(error = %err, "daemon IPC accept error");
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }

    tracing::info!("synvero-daemon shutting down");
    runtime.stop_all();
    let _ = fs::remove_file(&info_path);
}

fn handle_client(
    mut stream: TcpStream,
    expected_token: &str,
    pid: u32,
    started_at: Instant,
    runtime: &Arc<RuntimeManager>,
    shutdown: &Arc<AtomicBool>,
    info_path: &PathBuf,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let mut line = String::new();
    {
        let mut reader = BufReader::new(&stream);
        if reader.read_line(&mut line).is_err() {
            return;
        }
    }

    let req: DaemonRequest = match serde_json::from_str(line.trim()) {
        Ok(r) => r,
        Err(_) => return,
    };

    if req.token != expected_token {
        let _ = write_response(
            &mut stream,
            &DaemonResponse::Error {
                message: "unauthorized".into(),
            },
        );
        return;
    }

    let resp = match req.command.as_str() {
        "status" => DaemonResponse::Status(DaemonStatus {
            running: true,
            pid: Some(pid),
            uptime_secs: started_at.elapsed().as_secs(),
            active_jobs: runtime.all_snapshots().len() as u32,
            paused: runtime.is_paused(),
        }),
        "reload_jobs" => {
            runtime.reload_jobs();
            DaemonResponse::Ok
        }
        "set_paused" => {
            runtime.set_paused(req.paused.unwrap_or(false));
            DaemonResponse::Ok
        }
        "shutdown" => {
            shutdown.store(true, Ordering::Relaxed);
            let _ = fs::remove_file(info_path);
            DaemonResponse::Ok
        }
        other => DaemonResponse::Error {
            message: format!("unknown command '{other}'"),
        },
    };

    let _ = write_response(&mut stream, &resp);
}

fn write_response(stream: &mut TcpStream, resp: &DaemonResponse) -> std::io::Result<()> {
    let mut payload = serde_json::to_string(resp).unwrap_or_default();
    payload.push('\n');
    stream.write_all(payload.as_bytes())?;
    stream.flush()
}
