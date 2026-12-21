use crate::state::AppState;
use mail_domain::{
    AccountId, MailboxFolder, Message, MessageId, MessageLabel, MessagePage, PageCursor,
    SearchResult,
};
use tauri::State;

#[tauri::command]
pub async fn list_messages(
    state: State<'_, AppState>,
    account_id: String,
    folder: MailboxFolder,
    limit: Option<usize>,
    cursor: Option<PageCursor>,
) -> Result<MessagePage, String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    state
        .service
        .list_folder(&acc_id, folder, limit.unwrap_or(50), cursor)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_message(
    state: State<'_, AppState>,
    account_id: String,
    message_id: String,
    fetch_if_missing: Option<bool>,
) -> Result<Message, String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    let msg_id = MessageId::new(message_id).map_err(|e| e.to_string())?;
    state
        .service
        .get_message(&acc_id, &msg_id, fetch_if_missing.unwrap_or(true))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn search_messages(
    state: State<'_, AppState>,
    account_id: String,
    query: String,
    limit: Option<usize>,
) -> Result<SearchResult, String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    state
        .service
        .search_messages(&acc_id, &query, limit.unwrap_or(100))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_message_read(
    state: State<'_, AppState>,
    account_id: String,
    message_id: String,
    is_read: bool,
) -> Result<(), String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    let msg_id = MessageId::new(message_id).map_err(|e| e.to_string())?;
    state
        .service
        .set_message_read(&acc_id, &msg_id, is_read)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_message_starred(
    state: State<'_, AppState>,
    account_id: String,
    message_id: String,
    is_starred: bool,
) -> Result<(), String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    let msg_id = MessageId::new(message_id).map_err(|e| e.to_string())?;
    state
        .service
        .set_message_starred(&acc_id, &msg_id, is_starred)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn move_message_folder(
    state: State<'_, AppState>,
    account_id: String,
    message_id: String,
    target: MailboxFolder,
) -> Result<(), String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    let msg_id = MessageId::new(message_id).map_err(|e| e.to_string())?;
    state
        .service
        .move_message_folder(&acc_id, &msg_id, target)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn list_labels(
    state: State<'_, AppState>,
    account_id: String,
) -> Result<Vec<MessageLabel>, String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    state
        .service
        .list_labels(&acc_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn create_label(
    state: State<'_, AppState>,
    account_id: String,
    name: String,
    color: Option<String>,
) -> Result<MessageLabel, String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    state
        .service
        .create_label(&acc_id, &name, color.as_deref())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_message_labels(
    state: State<'_, AppState>,
    account_id: String,
    message_id: String,
    labels: Vec<String>,
) -> Result<Vec<String>, String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    let msg_id = MessageId::new(message_id).map_err(|e| e.to_string())?;
    state
        .service
        .set_message_labels(&acc_id, &msg_id, labels)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn delete_label(
    state: State<'_, AppState>,
    account_id: String,
    name: String,
) -> Result<(), String> {
    let acc_id = AccountId::new(account_id).map_err(|e| e.to_string())?;
    state
        .service
        .delete_label(&acc_id, &name)
        .await
        .map_err(|e| e.to_string())
}
