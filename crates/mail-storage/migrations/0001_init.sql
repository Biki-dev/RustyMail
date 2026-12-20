CREATE TABLE IF NOT EXISTS accounts (
    id TEXT PRIMARY KEY NOT NULL,
    email TEXT NOT NULL UNIQUE,
    provider TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS messages (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL,
    provider_message_id TEXT NOT NULL,
    provider_thread_id TEXT NOT NULL,
    sender_name TEXT,
    sender_email TEXT NOT NULL,
    recipients_json TEXT NOT NULL,
    subject TEXT NOT NULL,
    snippet TEXT NOT NULL,
    internal_date_ms INTEGER NOT NULL,
    label_ids_json TEXT NOT NULL,
    is_read INTEGER NOT NULL DEFAULT 0,
    is_starred INTEGER NOT NULL DEFAULT 0,
    attachments_json TEXT NOT NULL DEFAULT '[]',
    body_state TEXT NOT NULL DEFAULT 'missing',
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    UNIQUE(account_id, provider_message_id),
    FOREIGN KEY(account_id) REFERENCES accounts(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_messages_account_date_id
    ON messages(account_id, internal_date_ms DESC, id DESC);

CREATE INDEX IF NOT EXISTS idx_messages_account_starred
    ON messages(account_id, is_starred, internal_date_ms DESC, id DESC)
    WHERE is_starred = 1;

CREATE INDEX IF NOT EXISTS idx_messages_account_body_state
    ON messages(account_id, body_state, internal_date_ms DESC);

CREATE TABLE IF NOT EXISTS message_bodies (
    message_id TEXT PRIMARY KEY NOT NULL,
    text_body TEXT,
    sanitized_html_body TEXT,
    downloaded_at_ms INTEGER NOT NULL,
    FOREIGN KEY(message_id) REFERENCES messages(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS sync_state (
    account_id TEXT NOT NULL,
    sync_scope TEXT NOT NULL,
    page_token TEXT,
    status TEXT NOT NULL,
    last_successful_sync_ms INTEGER,
    last_error TEXT,
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY(account_id, sync_scope),
    FOREIGN KEY(account_id) REFERENCES accounts(id) ON DELETE CASCADE
);

CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
    message_id UNINDEXED,
    account_id UNINDEXED,
    subject,
    sender,
    snippet,
    body_text,
    tokenize = 'unicode61 remove_diacritics 2'
);
