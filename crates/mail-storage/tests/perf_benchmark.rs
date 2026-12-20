#![allow(clippy::unwrap_used, clippy::expect_used)]

//! Opt-in benchmark measuring SQLite + FTS5 performance on 100,000 synthetic messages.
//! Run with: cargo test -p mail-storage --test perf_benchmark -- --ignored --nocapture

use mail_application::{AccountRepository, MessageRepository};
use mail_domain::{
    Account, AccountId, EmailAddress, FetchedMessage, MailboxFolder, Provider, Recipient,
};
use mail_storage::{SqliteAccountRepository, SqliteDatabase, SqliteMessageRepository};
use std::time::Instant;
use tempfile::tempdir;

#[tokio::test]
#[ignore]
async fn benchmark_100k_messages() {
    let dir = tempdir().unwrap();
    let db_path = dir.path().join("bench-100k.db");
    let total = 100_000usize;
    let batch_size = 2_000usize;
    let acc_id = AccountId::new("bench-acc").unwrap();

    let db = SqliteDatabase::open(&db_path).unwrap();
    let accounts = SqliteAccountRepository::new(db.clone());
    let messages = SqliteMessageRepository::new(db.clone());
    accounts
        .upsert(&Account::new(acc_id.clone(), "bench@example.com", Provider::Gmail, 1).unwrap())
        .await
        .unwrap();

    let seed_start = Instant::now();
    for chunk_start in (0..total).step_by(batch_size) {
        let mut batch = Vec::with_capacity(batch_size);
        for i in chunk_start..(chunk_start + batch_size).min(total) {
            let label = if i % 3 == 0 {
                vec!["INBOX".to_string()]
            } else {
                vec![]
            };
            let needle = if i == 42_420 {
                "quasarbeacon"
            } else {
                "digest"
            };
            batch.push(FetchedMessage {
                provider_message_id: format!("p-{i}"),
                provider_thread_id: format!("t-{}", i / 2),
                sender: EmailAddress::new(
                    Some(format!("Sender {}", i % 500)),
                    format!("s{}@example.com", i % 500),
                ),
                recipients: vec![Recipient::to(EmailAddress::new(None, "bench@example.com"))],
                subject: format!("Weekly {needle} update #{i}"),
                snippet: format!(
                    "Synthetic preview text for message number {i} containing {needle}"
                ),
                internal_date_ms: 1_700_000_000_000 + (i as i64) * 1000,
                label_ids: label,
                is_read: i % 5 != 0,
                is_starred: i % 100 == 0,
                attachments: vec![],
                text_body: Some(format!("Body text for {needle} email #{i}")),
                sanitized_html_body: None,
                body_loaded: i % 10 == 0,
            });
        }
        messages
            .upsert_fetched_batch(&acc_id, &batch, 1_700_000_000_000)
            .await
            .unwrap();
    }
    println!(
        "Seeded {total} messages in {:.2}s (db size: {:.1} MB)",
        seed_start.elapsed().as_secs_f64(),
        std::fs::metadata(&db_path).unwrap().len() as f64 / (1024.0 * 1024.0)
    );
    drop(messages);
    drop(accounts);
    drop(db);

    // Cold reopen startup
    let reopen_start = Instant::now();
    let db = SqliteDatabase::open(&db_path).unwrap();
    let reopen_ms = reopen_start.elapsed().as_secs_f64() * 1000.0;
    let messages = SqliteMessageRepository::new(db);

    // Cold inbox load (50 rows)
    let inbox_cold_start = Instant::now();
    let page = messages
        .list_folder(&acc_id, MailboxFolder::Inbox, 50, None)
        .await
        .unwrap();
    let inbox_cold_ms = inbox_cold_start.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(page.items.len(), 50);

    // Warm inbox load (50 rows)
    let inbox_warm_start = Instant::now();
    let _ = messages
        .list_folder(&acc_id, MailboxFolder::Inbox, 50, None)
        .await
        .unwrap();
    let inbox_warm_ms = inbox_warm_start.elapsed().as_secs_f64() * 1000.0;

    // Single metadata lookup
    let sample_id = page.items[0].id.clone();
    let meta_start = Instant::now();
    let _ = messages
        .get_message_summary(&acc_id, &sample_id)
        .await
        .unwrap()
        .unwrap();
    let meta_ms = meta_start.elapsed().as_secs_f64() * 1000.0;

    // FTS5 search
    let search_start = Instant::now();
    let (hits, _) = messages.search(&acc_id, "quasarbeacon", 50).await.unwrap();
    let search_ms = search_start.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(hits.len(), 1);

    println!("Benchmark results (100,000 messages):");
    println!("  Reopen DB:         {reopen_ms:.2} ms");
    println!("  Inbox load (cold): {inbox_cold_ms:.2} ms");
    println!("  Inbox load (warm): {inbox_warm_ms:.2} ms");
    println!("  Metadata lookup:   {meta_ms:.2} ms");
    println!("  FTS5 search:       {search_ms:.2} ms");
}
