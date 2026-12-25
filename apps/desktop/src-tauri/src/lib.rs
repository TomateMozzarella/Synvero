mod commands;

use std::sync::Arc;

use commands::AppState;
use synvero_engine::SynveroService;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "synvero=info".into()),
        )
        .try_init();

    let service = SynveroService::open_default().expect("failed to initialize SynveroService");

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            service: Arc::new(service),
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::get_preferences,
            commands::update_preferences,
            commands::list_job_overviews,
            commands::upsert_job,
            commands::delete_job,
            commands::init_target_marker,
            commands::preview_job,
            commands::execute_job,
            commands::list_runs,
            commands::export_config_toml,
            commands::import_config_toml,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Synvero");
}
