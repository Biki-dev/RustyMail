mod commands;
mod state;

use state::AppState;
use tauri::{Emitter, Manager};
use tracing_subscriber::EnvFilter;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .try_init();

    let app_state = match AppState::initialize() {
        Ok(s) => s,
        Err(err) => {
            tracing::error!(error = %err, "Failed to initialize RustyMail state");
            eprintln!("RustyMail failed to start: {err}");
            std::process::exit(1);
        }
    };

    let sync_engine_for_events = app_state.sync_engine.clone();

    tauri::Builder::default()
        .manage(app_state)
        .setup(move |app| {
            let app_handle = app.handle().clone();
            let mut rx = sync_engine_for_events.subscribe();
            tauri::async_runtime::spawn(async move {
                while let Ok(event) = rx.recv().await {
                    let _ = app_handle.emit("rustymail://sync", event);
                }
            });

            // Auto-resume background sync for existing accounts on startup (non-blocking).
            let startup_state = app.state::<AppState>().inner().clone();
            tauri::async_runtime::spawn(async move {
                if startup_state.service.is_provider_configured() {
                    if let Ok(accounts) = startup_state.service.list_accounts().await {
                        for account in accounts {
                            let _ = startup_state.sync_engine.sync_account(&account.id).await;
                        }
                    }
                }
                // Keep polling periodically for newly received mail across connected accounts.
                startup_state.sync_engine.start_auto_poll();
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::account::get_bootstrap,
            commands::account::connect_gmail_account,
            commands::account::disconnect_account,
            commands::account::open_external_url,
            commands::messages::list_messages,
            commands::messages::get_message,
            commands::messages::search_messages,
            commands::messages::set_message_read,
            commands::messages::set_message_starred,
            commands::messages::move_message_folder,
            commands::messages::list_labels,
            commands::messages::create_label,
            commands::messages::delete_label,
            commands::messages::set_message_labels,
            commands::sync::get_sync_status,
            commands::sync::trigger_sync,
            commands::sync::pause_sync,
            commands::sync::resume_sync,
        ])
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| {
            tracing::error!(error = %e, "Error while running RustyMail desktop application");
        });
}
