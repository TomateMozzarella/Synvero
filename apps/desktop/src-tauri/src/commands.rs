use std::sync::Arc;

use synvero_core::{
    AppInfo, AppPreferences, ConflictRecord, ConflictResolution, DiagnosticsSummary,
    ExecutionResult, JobConfig, JobOverview, RunRecord, SyncPlan,
};
use synvero_engine::notify_ntfy::send_ntfy_async;
use synvero_engine::{RuntimeManager, SynveroService};
use tauri::State;

pub struct AppState {
    pub service: Arc<SynveroService>,
    pub runtime: Arc<RuntimeManager>,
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
    state: State<'_, AppState>,
    prefs: AppPreferences,
) -> Result<AppPreferences, String> {
    if let Err(err) = synvero_state::sync_autostart(prefs.start_on_boot, prefs.start_minimized_to_tray) {
        tracing::warn!(error = %err, "Failed to update OS autostart entry");
    }
    state
        .service
        .update_preferences(prefs)
        .map_err(|e| e.to_string())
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
    state: State<'_, AppState>,
    job_id: String,
    allow_guarded_deletions: bool,
) -> Result<ExecutionResult, String> {
    let service = Arc::clone(&state.service);
    tokio::task::spawn_blocking(move || {
        service
            .execute_job(&job_id, allow_guarded_deletions)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("task join error: {e}"))?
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
pub fn export_config_toml(state: State<'_, AppState>) -> Result<String, String> {
    state.service.export_config_toml().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn import_config_toml(state: State<'_, AppState>, raw_toml: String) -> Result<usize, String> {
    let count = state
        .service
        .import_config_toml(&raw_toml)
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
pub fn test_ntfy(state: State<'_, AppState>) -> Result<(), String> {
    let mut cfg = state
        .service
        .get_preferences()
        .map_err(|e| e.to_string())?
        .ntfy;
    cfg.enabled = true;
    cfg.notify_on_success = true;
    if cfg.topic.trim().is_empty() {
        return Err("ntfy topic is empty".to_string());
    }
    send_ntfy_async(
        &cfg,
        "Synvero Test Notification",
        "Synvero Homelab notifications are configured and working.",
        false,
    );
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
