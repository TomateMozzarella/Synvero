use std::backtrace::Backtrace;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use synvero_core::DiagnosticsSummary;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;

pub struct LoggingGuard {
    _file_guard: WorkerGuard,
}

/// Initializes daily rotating log files (`logs/synvero.YYYY-MM-DD.log`) and installs
/// a global panic hook that writes crash reports (`logs/crash-*.log`).
pub fn init_logging_and_crash_hook(logs_dir: &Path, app_version: &str) -> LoggingGuard {
    let _ = fs::create_dir_all(logs_dir);

    let file_appender = tracing_appender::rolling::daily(logs_dir, "synvero.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("synvero=info,synvero_engine=info,synvero_desktop_lib=info"));

    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(non_blocking)
        .try_init();

    install_crash_hook(logs_dir.to_path_buf(), app_version.to_string());

    tracing::info!(
        version = app_version,
        logs_dir = %logs_dir.display(),
        "Synvero logging initialized"
    );

    LoggingGuard { _file_guard: guard }
}

fn install_crash_hook(logs_dir: PathBuf, app_version: String) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let stamp = Utc::now().format("%Y%m%d-%H%M%S");
        let report_path = logs_dir.join(format!("crash-{stamp}.log"));
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "non-string panic payload".to_string()
        };
        let backtrace = Backtrace::force_capture();
        let report = format!(
            "Synvero Crash Report\n\
             Timestamp (UTC): {}\n\
             Version: {}\n\
             OS/Arch: {}/{}\n\
             Location: {}\n\
             Message: {}\n\n\
             Backtrace:\n{}\n",
            Utc::now().to_rfc3339(),
            app_version,
            std::env::consts::OS,
            std::env::consts::ARCH,
            location,
            payload,
            backtrace
        );
        let _ = fs::create_dir_all(&logs_dir);
        let _ = fs::write(&report_path, report);
        prev(info);
    }));
}

/// Collects the latest rotating log lines and any recorded crash report filenames.
pub fn collect_diagnostics(logs_dir: &Path, max_lines: usize) -> DiagnosticsSummary {
    let mut log_files: Vec<PathBuf> = Vec::new();
    let mut crash_reports: Vec<String> = Vec::new();

    if let Ok(entries) = fs::read_dir(logs_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("crash-") && name.ends_with(".log") {
                crash_reports.push(name);
            } else if name.starts_with("synvero.log") {
                log_files.push(path);
            }
        }
    }

    crash_reports.sort_by(|a, b| b.cmp(a));
    log_files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));

    let latest_log = log_files.first().cloned();
    let recent_log_lines = latest_log
        .as_ref()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|content| {
            let lines: Vec<String> = content.lines().map(ToOwned::to_owned).collect();
            let start = lines.len().saturating_sub(max_lines);
            lines[start..].to_vec()
        })
        .unwrap_or_default();

    DiagnosticsSummary {
        logs_dir: logs_dir.display().to_string(),
        latest_log_file: latest_log.map(|p| p.display().to_string()),
        crash_reports,
        recent_log_lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn collects_recent_logs_and_crash_reports() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("synvero.log.2026-12-25"), "line1\nline2\nline3\n").unwrap();
        fs::write(dir.path().join("crash-20261225-120000.log"), "crash").unwrap();

        let summary = collect_diagnostics(dir.path(), 2);
        assert_eq!(summary.crash_reports, vec!["crash-20261225-120000.log"]);
        assert_eq!(summary.recent_log_lines, vec!["line2", "line3"]);
        assert!(summary.latest_log_file.is_some());
    }
}
