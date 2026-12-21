ALTER TABLE messages ADD COLUMN custom_labels_json TEXT NOT NULL DEFAULT '[]';

CREATE TABLE IF NOT EXISTS labels (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL,
    name TEXT NOT NULL,
    color TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    UNIQUE(account_id, name),
    FOREIGN KEY(account_id) REFERENCES accounts(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_labels_account_name
    ON labels(account_id, name COLLATE NOCASE);
