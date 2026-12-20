use crate::state::AppState;
use mail_domain::{Account, AccountId};
use serde::Serialize;
use tauri::State;

#[derive(Debug, Serialize)]
pub struct AppBootstrap {
    pub accounts: Vec<Account>,
    pub provider_configured: bool,
}

#[tauri::command]
pub async fn get_bootstrap(state: State<'_, AppState>) -> Result<AppBootstrap, String> {
    let accounts = state
        .service
        .list_accounts()
        .await
        .map_err(|e| e.to_string())?;
    Ok(AppBootstrap {
        accounts,
        provider_configured: state.service.is_provider_configured(),
    })
}

#[tauri::command]
pub async fn connect_gmail_account(state: State<'_, AppState>) -> Result<Account, String> {
    let account = state
        .service
        .connect_account()
        .await
        .map_err(|e| e.to_string())?;

    // Kick off non-blocking initial inbox + progressive archive sync immediately.
    let engine = state.sync_engine.clone();
    let acc_id = account.id.clone();
    tokio::spawn(async move {
        if let Err(err) = engine.sync_account(&acc_id).await {
            tracing::warn!(error = %err, "Initial background sync stopped with error");
        }
    });

    Ok(account)
}

#[tauri::command]
pub async fn disconnect_account(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<(), String> {
    let id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    state.sync_engine.pause(&id);
    state
        .service
        .disconnect_account(&id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn open_external_url(raw_url: String) -> Result<(), String> {
    let parsed = url::Url::parse(raw_url.trim()).map_err(|_| "Invalid URL".to_string())?;
    match parsed.scheme() {
        "http" | "https" | "mailto" => {
            open::that_detached(parsed.as_str()).map_err(|e| format!("Could not open URL: {e}"))
        }
        _ => Err("Blocked unsupported URL scheme".to_string()),
    }
}
