use std::collections::HashMap;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use synvero_core::{
    AppInfo, AppPreferences, ArchivedVersionEntry, ConfigExportScope, ConflictRecord,
    ConflictResolution, DiagnosticsSummary, DirectoryEntry, ExecutionResult, JobConfig,
    JobOverview, QuickFolderEntry, RunRecord, SyncPlan, ThemePreference, UpdateCheckResult,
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
    if let Err(err) =
        synvero_state::sync_autostart(prefs.start_on_boot, prefs.start_minimized_to_tray)
    {
        tracing::warn!(error = %err, "Failed to update OS autostart entry");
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

#[tauri::command]
pub fn upsert_job(state: State<'_, AppState>, job: JobConfig) -> Result<JobConfig, String> {
    let saved = state.service.upsert_job(job).map_err(|e| e.to_string())?;
    state.runtime.reload_jobs();
    Ok(saved)
}

#[tauri::command]
pub fn delete_job(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    state.service.delete_job(&job_id).map_err(|e| e.to_string())?;
    state.runtime.reload_jobs();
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

    let result = tokio::task::spawn_blocking(move || {
        service
            .execute_job_with_progress(
                &job_id,
                allow_guarded_deletions,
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
) -> Result<String, String> {
    state
        .service
        .export_config_scoped(scope.unwrap_or(ConfigExportScope::All))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn import_config_toml(
    state: State<'_, AppState>,
    raw_toml: String,
    scope: Option<ConfigExportScope>,
) -> Result<usize, String> {
    let count = state
        .service
        .import_config_scoped(&raw_toml, scope.unwrap_or(ConfigExportScope::All))
        .map_err(|e| e.to_string())?;
    state.runtime.reload_jobs();
    Ok(count)
}

#[tauri::command]
pub fn get_runtime_paused(state: State<'_, AppState>) -> bool {
    state.runtime.is_paused()
}

#[tauri::command]
pub fn set_runtime_paused(state: State<'_, AppState>, paused: bool) -> bool {
    state.runtime.set_paused(paused);
    state.runtime.is_paused()
}

#[tauri::command]
pub fn get_diagnostics(state: State<'_, AppState>) -> DiagnosticsSummary {
    state.service.get_diagnostics(120)
}

#[tauri::command]
pub async fn check_for_updates() -> Result<UpdateCheckResult, String> {
    tokio::task::spawn_blocking(|| {
        synvero_engine::updater::check_for_updates(env!("CARGO_PKG_VERSION"))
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
