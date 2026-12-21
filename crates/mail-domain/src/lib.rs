pub mod account;
pub mod message;
pub mod sync;

pub use account::{Account, AccountId, DomainError, Provider};
pub use message::{
    AttachmentMetadata, BodyState, EmailAddress, FetchedMessage, MailboxFolder, Message,
    MessageBody, MessageId, MessageLabel, MessagePage, MessageSummary, PageCursor, Recipient,
    RecipientKind, SearchResult,
};
pub use sync::{SyncOverview, SyncScope, SyncState, SyncStatusKind};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_id_rejects_blank_values() {
        assert!(AccountId::new("").is_err());
        assert!(AccountId::new("   ").is_err());
        let id = AccountId::new(" acc-1 ").expect("valid account id");
        assert_eq!(id.as_str(), "acc-1");
    }

    #[test]
    fn account_normalizes_email_and_validates() {
        let id = AccountId::generate();
        let acc = Account::new(
            id.clone(),
            "  Alice@Example.COM ",
            Provider::Gmail,
            1_700_000_000,
        )
        .expect("valid account");
        assert_eq!(acc.id, id);
        assert_eq!(acc.email, "alice@example.com");
        assert_eq!(acc.provider, Provider::Gmail);

        assert!(Account::new(id, "not-an-email", Provider::Gmail, 0).is_err());
    }

    #[test]
    fn message_handles_optional_subject_and_multiple_recipients() {
        let summary = MessageSummary {
            id: MessageId::new("m1").expect("id"),
            account_id: AccountId::new("a1").expect("id"),
            provider_message_id: "pm1".into(),
            provider_thread_id: "pt1".into(),
            sender: EmailAddress::new(None, "sender@example.com"),
            recipients: vec![
                Recipient::to(EmailAddress::new(Some("Bob".into()), "bob@example.com")),
                Recipient::cc(EmailAddress::new(Some(" ".into()), "carol@example.com")),
            ],
            subject: "   ".into(),
            snippet: "".into(),
            internal_date_ms: 42,
            label_ids: vec!["INBOX".into(), "UNREAD".into()],
            custom_labels: vec![],
            is_read: false,
            is_starred: false,
            has_attachments: false,
            attachments: vec![],
            body_state: BodyState::Missing,
        };

        assert_eq!(summary.display_subject(), "(no subject)");
        assert_eq!(summary.sender.display_name(), "sender@example.com");
        assert_eq!(summary.recipients.len(), 2);
        assert_eq!(summary.recipients[0].kind, RecipientKind::To);
        assert_eq!(summary.recipients[0].address.display_name(), "Bob");
        assert_eq!(summary.recipients[1].kind, RecipientKind::Cc);
        assert_eq!(summary.recipients[1].address.name, None);
        assert!(summary.has_label("inbox"));
    }

    #[test]
    fn email_address_falls_back_when_empty() {
        let addr = EmailAddress::new(Some("".into()), "");
        assert_eq!(addr.display_name(), "Unknown sender");
    }

    #[test]
    fn enum_db_round_trips() {
        assert_eq!(
            Provider::from_db_str(Provider::Gmail.as_str()).unwrap(),
            Provider::Gmail
        );
        assert!(Provider::from_db_str("unknown").is_err());

        for s in [SyncScope::Inbox, SyncScope::Archive] {
            assert_eq!(SyncScope::from_db_str(s.as_str()).unwrap(), s);
        }
        assert!(SyncScope::from_db_str("other").is_err());

        for st in [
            SyncStatusKind::Idle,
            SyncStatusKind::Syncing,
            SyncStatusKind::Paused,
            SyncStatusKind::RateLimited,
            SyncStatusKind::Completed,
            SyncStatusKind::Error,
        ] {
            assert_eq!(SyncStatusKind::from_db_str(st.as_str()).unwrap(), st);
        }
        assert!(SyncStatusKind::from_db_str("bogus").is_err());

        for bs in [
            BodyState::Missing,
            BodyState::Pending,
            BodyState::Available,
            BodyState::Failed,
        ] {
            assert_eq!(BodyState::from_db_str(bs.as_str()).unwrap(), bs);
        }
        assert!(BodyState::from_db_str("nope").is_err());
    }
}
