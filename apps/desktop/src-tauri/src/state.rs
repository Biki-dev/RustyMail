use mail_application::{MailService, SyncConfig, SyncEngine};
use mail_google::GoogleGmailProvider;
use mail_storage::{
    SqliteAccountRepository, SqliteDatabase, SqliteMessageRepository, SqliteSyncStateRepository,
};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub service: Arc<MailService>,
    pub sync_engine: Arc<SyncEngine>,
}

impl AppState {
    pub fn initialize() -> anyhow::Result<Self> {
        // Load optional .env from cwd or workspace root without overriding explicit env vars.
        let _ = dotenvy::dotenv();

        let db_path = resolve_database_path()?;
        tracing::info!(path = %db_path.display(), "Opening local SQLite database");

        let db = SqliteDatabase::open(&db_path)?;
        let accounts = Arc::new(SqliteAccountRepository::new(db.clone()));
        let messages = Arc::new(SqliteMessageRepository::new(db.clone()));
        let sync_states = Arc::new(SqliteSyncStateRepository::new(db));
        let provider = Arc::new(GoogleGmailProvider::from_env());

        let service = Arc::new(MailService::new(accounts, messages, sync_states, provider));
        let sync_engine = Arc::new(SyncEngine::new(service.clone(), SyncConfig::default()));

        Ok(Self {
            service,
            sync_engine,
        })
    }
}

fn resolve_database_path() -> anyhow::Result<PathBuf> {
    let base = dirs::data_local_dir()
        .or_else(dirs::home_dir)
        .ok_or_else(|| anyhow::anyhow!("Could not determine OS application data directory"))?;
    Ok(base.join("rustymail").join("rustymail.db"))
}
