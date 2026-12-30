use std::collections::HashMap;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use synvero_core::{
    AppInfo, AppPreferences, ArchivedVersionEntry, ConfigExportScope, ConflictRecord,
    ConflictResolution, DaemonStatus, DiagnosticsSummary, DirectoryEntry, ExecutionResult,
    JobConfig, JobOverview, QuickFolderEntry, RunRecord, SyncPlan, ThemePreference,
    UpdateCheckResult,
};
use synvero_engine::notifications::{
    test_provider, SECRET_GOTIFY_TOKEN, SECRET_SMTP_PASSWORD,
};
use synvero_engine::{RuntimeManager, SynveroService};
use tauri::{AppHandle, Emitter, Manager, State, Theme};
use tauri_plugin_notification::NotificationExt;

pub struct AppState {
    pub service: Arc<SynveroService>,
    pub runtime: Arc<RuntimeManager>,
    pub cancel_flags: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
}

pub(crate) fn apply_window_theme(app: &AppHandle, theme: ThemePreference) {
    if let Some(window) = app.get_webview_window("main") {
        let native_theme = match theme {
            ThemePreference::Dark => Some(Theme::Dark),
            ThemePreference::Light => Some(Theme::Light),
            ThemePreference::System => None,
        };
        let _ = window.set_theme(native_theme);

        #[cfg(windows)]
        {
            let is_dark = match theme {
                ThemePreference::Dark => true,
                ThemePreference::Light => false,
                ThemePreference::System => matches!(window.theme(), Ok(Theme::Dark)),
            };
            if let Ok(hwnd) = window.hwnd() {
                apply_windows_dwm_caption(hwnd.0 as isize, is_dark);
            }
        }
    }
}

#[cfg(windows)]
fn apply_windows_dwm_caption(hwnd: isize, is_dark: bool) {
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            dw_attribute: u32,
            pv_attribute: *const std::ffi::c_void,
            cb_attribute: u32,
        ) -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn SetWindowPos(
            hwnd: isize,
            hwnd_insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            u_flags: u32,
        ) -> i32;
    }

    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOZORDER: u32 = 0x0004;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;

    let dark_val: u32 = u32::from(is_dark);
    // COLORREF is 0x00BBGGRR: Dark #10151e -> 0x001E1510, Light #eef3f9 -> 0x00F9F3EE
    let caption_color: u32 = if is_dark { 0x001E_1510 } else { 0x00F9_F3EE };

    // SAFETY: `hwnd` is the live main window HWND and pointers refer to stack u32 values.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_val as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption_color as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = SetWindowPos(
            hwnd,
            0,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

#[tauri::command]
pub fn get_app_info(state: State<'_, AppState>) -> Result<AppInfo, String> {
    Ok(state.service.app_info())
}

#[tauri::command]
pub fn get_preferences(state: State<'_, AppState>) -> Result<AppPreferences, String> {
    state.service.get_preferences().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_preferences(
    app: AppHandle,
    state: State<'_, AppState>,
    prefs: AppPreferences,
) -> Result<AppPreferences, String> {
    apply_window_theme(&app, prefs.theme);
    if let Err(err) = synvero_state::sync_autostart_with_daemon(
        prefs.start_on_boot,
        prefs.start_minimized_to_tray,
        prefs.use_background_daemon,
    ) {
        tracing::warn!(error = %err, "Failed to update OS autostart entry");
    }
    let data_dir = state.service.paths().data_dir.clone();
    if prefs.use_background_daemon {
        if synvero_engine::daemon_client::start_daemon(&data_dir).is_ok() {
            state.runtime.stop_all();
        }
    } else if synvero_engine::daemon_client::query_daemon_status(&data_dir).running {
        let _ = synvero_engine::daemon_client::stop_daemon(&data_dir);
        state.runtime.reload_jobs();
    }
    state
        .service
        .update_preferences(prefs)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_notification_secret(key: String, value: String) -> Result<(), String> {
    let allowed = matches!(key.as_str(), SECRET_GOTIFY_TOKEN | SECRET_SMTP_PASSWORD);
    if !allowed {
        return Err("Unsupported secret key".to_string());
    }
    synvero_state::set_secret(&key, &value).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn test_notification_provider(
    app: AppHandle,
    state: State<'_, AppState>,
    provider: String,
) -> Result<(), String> {
    if provider == "desktop" {
        app.notification()
            .builder()
            .title("Synvero")
            .body("Desktop notifications are active.")
            .show()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    let prefs = state.service.get_preferences().map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || test_provider(&prefs, &provider))
        .await
        .map_err(|e| format!("task join error: {e}"))?
}

#[tauri::command]
pub async fn list_job_overviews(state: State<'_, AppState>) -> Result<Vec<JobOverview>, String> {
    let service = Arc::clone(&state.service);
    let runtime = Arc::clone(&state.runtime);
    tokio::task::spawn_blocking(move || {
        service
            .list_job_overviews_with_runtime(|job| runtime.snapshot_for(&job.id, &job.trigger))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("task join error: {e}"))?
}

fn reload_active_scheduler(state: &AppState) {
    let data_dir = &state.service.paths().data_dir;
    if synvero_engine::daemon_client::query_daemon_status(data_dir).running {
        synvero_engine::daemon_client::notify_daemon_reload(data_dir);
    } else {
        state.runtime.reload_jobs();
    }
}

#[tauri::command]
pub fn upsert_job(state: State<'_, AppState>, job: JobConfig) -> Result<JobConfig, String> {
    let saved = state.service.upsert_job(job).map_err(|e| e.to_string())?;
    reload_active_scheduler(&state);
    Ok(saved)
}

#[tauri::command]
pub fn delete_job(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    state.service.delete_job(&job_id).map_err(|e| e.to_string())?;
    reload_active_scheduler(&state);
    Ok(())
}

#[tauri::command]
pub fn init_target_marker(
    state: State<'_, AppState>,
    target_path: String,
    marker_id: Option<String>,
) -> Result<String, String> {
    state
        .service
        .init_target_marker(&target_path, marker_id.as_deref())
        .map(|m| m.marker_id)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn preview_job(state: State<'_, AppState>, job_id: String) -> Result<SyncPlan, String> {
    let service = Arc::clone(&state.service);
    tokio::task::spawn_blocking(move || service.preview_job(&job_id).map_err(|e| e.to_string()))
        .await
        .map_err(|e| format!("task join error: {e}"))?
}

#[tauri::command]
pub async fn execute_job(
    app: AppHandle,
    state: State<'_, AppState>,
    job_id: String,
    allow_guarded_deletions: bool,
    skip_paths: Option<Vec<String>>,
    expected_plan_fingerprint: Option<String>,
) -> Result<ExecutionResult, String> {
    let service = Arc::clone(&state.service);
    let cancel_flag = Arc::new(AtomicBool::new(false));
    state
        .cancel_flags
        .lock()
        .unwrap()
        .insert(job_id.clone(), Arc::clone(&cancel_flag));

    let flags_cleanup = Arc::clone(&state.cancel_flags);
    let job_id_cleanup = job_id.clone();
    let app_for_emit = app.clone();
    let progress_cb: synvero_engine::ProgressCallback = Arc::new(move |evt| {
        let _ = app_for_emit.emit("synvero://sync-progress", evt);
    });
    let skip_list = skip_paths.unwrap_or_default();

    let result = tokio::task::spawn_blocking(move || {
        service
            .execute_job_verified(
                &job_id,
                allow_guarded_deletions,
                &skip_list,
                expected_plan_fingerprint.as_deref(),
                Some(cancel_flag),
                Some(progress_cb),
            )
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("task join error: {e}"))?;

    flags_cleanup.lock().unwrap().remove(&job_id_cleanup);

    if let Ok(ref res) = result {
        if let Ok(prefs) = state.service.get_preferences() {
            if prefs.desktop_toasts {
                let changed = res.run.files_copied + res.run.files_updated + res.run.files_deleted;
                if res.run.error_count > 0 && prefs.notification_events.on_error {
                    let _ = app
                        .notification()
                        .builder()
                        .title(format!("Synvero: {}", res.run.job_name))
                        .body(format!("{} file(s) failed during sync.", res.run.error_count))
                        .show();
                } else if changed > 0 && prefs.notification_events.on_sync_completed {
                    let _ = app
                        .notification()
                        .builder()
                        .title(format!("Synvero: {}", res.run.job_name))
                        .body(format!(
                            "+{} new, {} updated, {} deleted",
                            res.run.files_copied, res.run.files_updated, res.run.files_deleted
                        ))
                        .show();
                }
            }
        }
    }

    result
}

#[tauri::command]
pub fn cancel_job(state: State<'_, AppState>, job_id: String) -> bool {
    if let Some(flag) = state.cancel_flags.lock().unwrap().get(&job_id) {
        flag.store(true, Ordering::Relaxed);
        true
    } else {
        false
    }
}

#[tauri::command]
pub fn list_runs(
    state: State<'_, AppState>,
    job_id: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<RunRecord>, String> {
    state
        .service
        .list_runs(job_id.as_deref(), limit.unwrap_or(50))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn export_config_toml(
    state: State<'_, AppState>,
    scope: Option<ConfigExportScope>,
    password: Option<String>,
) -> Result<String, String> {
    state
        .service
        .export_config_scoped(scope.unwrap_or(ConfigExportScope::All), password.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn import_config_toml(
    state: State<'_, AppState>,
    raw_toml: String,
    scope: Option<ConfigExportScope>,
    password: Option<String>,
) -> Result<usize, String> {
    let count = state
        .service
        .import_config_scoped(
            &raw_toml,
            scope.unwrap_or(ConfigExportScope::All),
            password.as_deref(),
        )
        .map_err(|e| e.to_string())?;
    reload_active_scheduler(&state);
    Ok(count)
}

#[tauri::command]
pub fn get_runtime_paused(state: State<'_, AppState>) -> bool {
    let status = synvero_engine::daemon_client::query_daemon_status(&state.service.paths().data_dir);
    if status.running {
        status.paused
    } else {
        state.runtime.is_paused()
    }
}

#[tauri::command]
pub fn set_runtime_paused(state: State<'_, AppState>, paused: bool) -> bool {
    let data_dir = &state.service.paths().data_dir;
    if synvero_engine::daemon_client::query_daemon_status(data_dir).running {
        let _ = synvero_engine::daemon_client::set_daemon_paused(data_dir, paused);
    }
    state.runtime.set_paused(paused);
    paused
}

#[tauri::command]
pub fn get_diagnostics(state: State<'_, AppState>) -> DiagnosticsSummary {
    state.service.get_diagnostics(120)
}

#[tauri::command]
pub async fn check_for_updates(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UpdateCheckResult, String> {
    let portable = state.service.paths().portable_mode;
    let res = tokio::task::spawn_blocking(move || {
        synvero_engine::updater::check_for_updates(env!("CARGO_PKG_VERSION"), portable)
    })
    .await
    .map_err(|e| format!("task join error: {e}"))??;

    if res.update_available {
        if let Ok(prefs) = state.service.get_preferences() {
            if prefs.desktop_toasts && prefs.notification_events.on_update_available {
                let is_de = prefs.language == synvero_core::LanguagePreference::De;
                let title = if is_de {
                    format!("Synvero v{} verfügbar", res.latest_version)
                } else {
                    format!("Synvero v{} available", res.latest_version)
                };
                let body = if is_de {
                    "Klicke in Synvero auf „Jetzt aktualisieren“, um das Update direkt zu installieren."
                } else {
                    "Click \"Update now\" in Synvero to install the update directly."
                };
                let _ = app.notification().builder().title(title).body(body).show();
            }
        }
    }

    Ok(res)
}

#[tauri::command]
pub async fn install_update(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    let portable = state.service.paths().portable_mode;
    let app_for_emit = app.clone();
    tokio::task::spawn_blocking(move || {
        synvero_engine::updater::download_and_install_update_with_progress(
            env!("CARGO_PKG_VERSION"),
            portable,
            move |evt| {
                let _ = app_for_emit.emit("synvero://update-progress", evt);
            },
        )
    })
    .await
    .map_err(|e| format!("task join error: {e}"))?
}

#[tauri::command]
pub fn get_quick_folders(state: State<'_, AppState>) -> Result<Vec<QuickFolderEntry>, String> {
    state.service.get_quick_folders().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_subdirectories(path: String) -> Result<Vec<DirectoryEntry>, String> {
    tokio::task::spawn_blocking(move || synvero_engine::browser::list_subdirectories(&path))
        .await
        .map_err(|e| format!("task join error: {e}"))?
}

#[tauri::command]
pub async fn list_archived_versions(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<Vec<ArchivedVersionEntry>, String> {
    let service = Arc::clone(&state.service);
    tokio::task::spawn_blocking(move || {
        service
            .list_archived_versions(&job_id)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("task join error: {e}"))?
}

#[tauri::command]
pub async fn restore_archived_version(
    state: State<'_, AppState>,
    job_id: String,
    archived_relative_path: String,
    original_relative_path: String,
) -> Result<(), String> {
    let service = Arc::clone(&state.service);
    tokio::task::spawn_blocking(move || {
        service
            .restore_archived_version(&job_id, &archived_relative_path, &original_relative_path)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("task join error: {e}"))?
}

#[tauri::command]
pub async fn undo_last_run(state: State<'_, AppState>, job_id: String) -> Result<u32, String> {
    let service = Arc::clone(&state.service);
    tokio::task::spawn_blocking(move || service.undo_last_run(&job_id).map_err(|e| e.to_string()))
        .await
        .map_err(|e| format!("task join error: {e}"))?
}

#[tauri::command]
pub fn get_statistics(state: State<'_, AppState>) -> Result<synvero_core::SyncStatistics, String> {
    state.service.get_statistics().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_daemon_status(state: State<'_, AppState>) -> DaemonStatus {
    synvero_engine::daemon_client::query_daemon_status(&state.service.paths().data_dir)
}

#[tauri::command]
pub async fn start_daemon(state: State<'_, AppState>) -> Result<DaemonStatus, String> {
    let data_dir = state.service.paths().data_dir.clone();
    let runtime = Arc::clone(&state.runtime);
    tokio::task::spawn_blocking(move || {
        let status = synvero_engine::daemon_client::start_daemon(&data_dir)?;
        if status.running {
            runtime.stop_all();
        }
        Ok(status)
    })
    .await
    .map_err(|e| format!("task join error: {e}"))?
}

#[tauri::command]
pub async fn stop_daemon(state: State<'_, AppState>) -> Result<(), String> {
    let data_dir = state.service.paths().data_dir.clone();
    let runtime = Arc::clone(&state.runtime);
    tokio::task::spawn_blocking(move || {
        synvero_engine::daemon_client::stop_daemon(&data_dir)?;
        runtime.reload_jobs();
        Ok(())
    })
    .await
    .map_err(|e| format!("task join error: {e}"))?
}

#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !trimmed.starts_with("https://github.com/TomateMozzarella/Synvero") {
        return Err("Only official Synvero GitHub URLs may be opened.".to_string());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("cmd")
            .args(["/C", "start", "", trimmed])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn open_in_explorer(path: String) -> Result<(), String> {
    let p = std::path::Path::new(&path);
    if !p.exists() {
        return Err(format!("Path does not exist: {path}"));
    }
    #[cfg(windows)]
    {
        Command::new("explorer")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(&path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn list_conflicts(
    state: State<'_, AppState>,
    job_id: Option<String>,
) -> Result<Vec<ConflictRecord>, String> {
    state
        .service
        .list_conflicts(job_id.as_deref())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn resolve_conflict(
    state: State<'_, AppState>,
    conflict_id: String,
    resolution: ConflictResolution,
) -> Result<(), String> {
    let service = Arc::clone(&state.service);
    tokio::task::spawn_blocking(move || {
        service
            .resolve_conflict(&conflict_id, resolution)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("task join error: {e}"))?
}

#[tauri::command]
pub fn save_remote_endpoint_secret(uri: String, password: String) -> Result<(), String> {
    synvero_engine::save_remote_endpoint_secret(&uri, &password)
}

#[tauri::command]
pub async fn test_remote_endpoint(
    uri: String,
    password: Option<String>,
) -> Result<String, String> {
    tokio::task::spawn_blocking(move || {
        synvero_engine::test_remote_endpoint(&uri, password.as_deref())
    })
    .await
    .map_err(|e| format!("task join error: {e}"))?
}
