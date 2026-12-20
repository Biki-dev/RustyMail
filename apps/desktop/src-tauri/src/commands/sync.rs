use crate::state::AppState;
use mail_domain::{AccountId, SyncOverview};
use tauri::State;

#[tauri::command]
pub async fn get_sync_status(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<SyncOverview, String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    state
        .sync_engine
        .overview(&acc_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn trigger_sync(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<SyncOverview, String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    state.sync_engine.resume(&acc_id);

    let engine = state.sync_engine.clone();
    let spawn_id = acc_id.clone();
    tokio::spawn(async move {
        if let Err(err) = engine.sync_account(&spawn_id).await {
            tracing::warn!(error = %err, "Background sync finished with error");
        }
    });

    state
        .sync_engine
        .overview(&acc_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn pause_sync(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<SyncOverview, String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    state.sync_engine.pause(&acc_id);
    state
        .sync_engine
        .overview(&acc_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn resume_sync(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<SyncOverview, String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    state.sync_engine.resume(&acc_id);

    let engine = state.sync_engine.clone();
    let spawn_id = acc_id.clone();
    tokio::spawn(async move {
        if let Err(err) = engine.sync_account(&spawn_id).await {
            tracing::warn!(error = %err, "Resumed background sync finished with error");
        }
    });

    state
        .sync_engine
        .overview(&acc_id)
        .await
        .map_err(|e| e.to_string())
}
