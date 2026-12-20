use crate::state::AppState;
use mail_domain::{
    AccountId, MailboxFolder, Message, MessageId, MessagePage, PageCursor, SearchResult,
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
