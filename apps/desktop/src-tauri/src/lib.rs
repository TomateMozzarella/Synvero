mod commands;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use commands::AppState;
use synvero_engine::{RuntimeManager, SynveroService};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, WindowEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let service =
        Arc::new(SynveroService::open_default().expect("failed to initialize SynveroService"));
    let _log_guard = synvero_state::init_logging_and_crash_hook(
        &service.paths().logs_dir,
        env!("CARGO_PKG_VERSION"),
    );

    let runtime = Arc::new(RuntimeManager::new(Arc::clone(&service)));
    let initial_prefs = service.get_preferences().unwrap_or_default();
    let mut daemon_active = false;
    if initial_prefs.use_background_daemon {
        if let Ok(status) = synvero_engine::daemon_client::start_daemon(&service.paths().data_dir) {
            daemon_active = status.running;
        }
    } else if synvero_engine::daemon_client::query_daemon_status(&service.paths().data_dir).running
    {
        daemon_active = true;
    }
    if !daemon_active {
        runtime.reload_jobs();
    }
    if let Err(err) = synvero_state::sync_autostart_with_daemon(
        initial_prefs.start_on_boot,
        initial_prefs.start_minimized_to_tray,
        initial_prefs.use_background_daemon,
    ) {
        tracing::warn!(error = %err, "Failed to sync OS autostart entry on startup");
    }

    let start_minimized_arg = std::env::args().any(|a| a == "--minimized");

    let app_state = AppState {
        service: Arc::clone(&service),
        runtime: Arc::clone(&runtime),
        cancel_flags: Arc::new(Mutex::new(HashMap::new())),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(app_state)
        .setup(move |app| {
            let daemon_owns_tray = cfg!(windows) && daemon_active;
            if let Some(icon) = app.default_window_icon().cloned() {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.set_icon(icon.clone());
                }
                if !daemon_owns_tray {
                    let show_item =
                        MenuItem::with_id(app, "show", "Open Synvero", true, None::<&str>)?;
                    let pause_item = MenuItem::with_id(
                        app,
                        "toggle_pause",
                        "Pause / Resume Background Sync",
                        true,
                        None::<&str>,
                    )?;
                    let quit_item =
                        MenuItem::with_id(app, "quit", "Quit Synvero", true, None::<&str>)?;
                    let menu = Menu::with_items(app, &[&show_item, &pause_item, &quit_item])?;

                    let tray_builder = TrayIconBuilder::new()
                        .icon(icon)
                        .menu(&menu)
                        .tooltip("Synvero — File Sync")
                        .on_menu_event(|app, event| match event.id.as_ref() {
                            "show" => {
                                if let Some(window) = app.get_webview_window("main") {
                                    let _ = window.show();
                                    let _ = window.unminimize();
                                    let _ = window.set_focus();
                                }
                            }
                            "toggle_pause" => {
                                let state = app.state::<AppState>();
                                let data_dir = &state.service.paths().data_dir;
                                let daemon =
                                    synvero_engine::daemon_client::query_daemon_status(data_dir);
                                if daemon.running {
                                    let _ = synvero_engine::daemon_client::set_daemon_paused(
                                        data_dir,
                                        !daemon.paused,
                                    );
                                } else {
                                    let next = !state.runtime.is_paused();
                                    state.runtime.set_paused(next);
                                }
                            }
                            "quit" => {
                                let state = app.state::<AppState>();
                                state.runtime.stop_all();
                                app.exit(0);
                            }
                            _ => {}
                        })
                        .on_tray_icon_event(|tray, event| {
                            if let TrayIconEvent::Click {
                                button: MouseButton::Left,
                                button_state: MouseButtonState::Up,
                                ..
                            } = event
                            {
                                let app = tray.app_handle();
                                if let Some(window) = app.get_webview_window("main") {
                                    let _ = window.show();
                                    let _ = window.unminimize();
                                    let _ = window.set_focus();
                                }
                            }
                        });
                    let _tray = tray_builder.build(app)?;
                }
            }

            let state = app.state::<AppState>();
            if let Ok(prefs) = state.service.get_preferences() {
                commands::apply_window_theme(app.handle(), prefs.theme);
            }

            if !start_minimized_arg {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                let prefs = state.service.get_preferences().unwrap_or_default();
                let daemon_running = prefs.use_background_daemon
                    && synvero_engine::daemon_client::query_daemon_status(
                        &state.service.paths().data_dir,
                    )
                    .running;
                if daemon_running {
                    // Headless daemon owns background sync; exit UI cleanly to free all WebView2 RAM.
                    state.runtime.stop_all();
                } else if prefs.close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    state.runtime.stop_all();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::get_preferences,
            commands::update_preferences,
            commands::set_notification_secret,
            commands::test_notification_provider,
            commands::list_job_overviews,
            commands::upsert_job,
            commands::delete_job,
            commands::init_target_marker,
            commands::preview_job,
            commands::execute_job,
            commands::cancel_job,
            commands::list_runs,
            commands::export_config_toml,
            commands::import_config_toml,
            commands::get_runtime_paused,
            commands::set_runtime_paused,
            commands::get_diagnostics,
            commands::check_for_updates,
            commands::install_update,
            commands::get_quick_folders,
            commands::list_subdirectories,
            commands::list_archived_versions,
            commands::restore_archived_version,
            commands::undo_last_run,
            commands::get_statistics,
            commands::get_daemon_status,
            commands::start_daemon,
            commands::stop_daemon,
            commands::open_external_url,
            commands::open_in_explorer,
            commands::list_conflicts,
            commands::resolve_conflict,
            commands::save_remote_endpoint_secret,
            commands::test_remote_endpoint,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Synvero");
}
