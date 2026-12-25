use std::sync::Arc;

use synvero_core::{
    AppInfo, AppPreferences, ExecutionResult, JobConfig, JobOverview, RunRecord, SyncPlan,
};
use synvero_engine::SynveroService;
use tauri::State;

pub struct AppState {
    pub service: Arc<SynveroService>,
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
    state
        .service
        .update_preferences(prefs)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_job_overviews(state: State<'_, AppState>) -> Result<Vec<JobOverview>, String> {
    let service = Arc::clone(&state.service);
    tokio::task::spawn_blocking(move || service.list_job_overviews().map_err(|e| e.to_string()))
        .await
        .map_err(|e| format!("task join error: {e}"))?
}

#[tauri::command]
pub fn upsert_job(state: State<'_, AppState>, job: JobConfig) -> Result<JobConfig, String> {
    state.service.upsert_job(job).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_job(state: State<'_, AppState>, job_id: String) -> Result<(), String> {
    state.service.delete_job(&job_id).map_err(|e| e.to_string())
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
    state
        .service
        .import_config_toml(&raw_toml)
        .map_err(|e| e.to_string())
}
