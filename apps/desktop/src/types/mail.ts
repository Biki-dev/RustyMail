export type Provider = 'gmail';

export interface Account {
  id: string;
  email: string;
  provider: Provider;
  created_at_ms: number;
  updated_at_ms: number;
}

export interface EmailAddress {
  name: string | null;
  email: string;
}

export type RecipientKind = 'to' | 'cc' | 'bcc';

export interface Recipient {
  kind: RecipientKind;
  address: EmailAddress;
}

export interface AttachmentMetadata {
  id: string;
  filename: string;
  mime_type: string;
  size_bytes: number;
}

export type BodyState = 'missing' | 'pending' | 'available' | 'failed';

export type MailboxFolder =
  | 'inbox'
  | 'starred'
  | 'sent'
  | 'drafts'
  | 'archive'
  | 'spam'
  | 'trash';

export interface MessageLabel {
  id: string;
  account_id: string;
  name: string;
  color: string;
}

export interface MessageSummary {
  id: string;
  account_id: string;
  provider_message_id: string;
  provider_thread_id: string;
  sender: EmailAddress;
  recipients: Recipient[];
  subject: string;
  snippet: string;
  internal_date_ms: number;
  label_ids: string[];
  custom_labels?: string[];
  is_read: boolean;
  is_starred: boolean;
  has_attachments: boolean;
  attachments: AttachmentMetadata[];
  body_state: BodyState;
}

export interface MessageBody {
  message_id: string;
  text_body: string | null;
  sanitized_html_body: string | null;
  downloaded_at_ms: number;
}

export interface Message {
  summary: MessageSummary;
  body: MessageBody | null;
}

export interface PageCursor {
  internal_date_ms: number;
  id: string;
}

export interface MessagePage {
  items: MessageSummary[];
  next_cursor: PageCursor | null;
  has_more: boolean;
}

export interface SearchResult {
  query: string;
  items: MessageSummary[];
  total_indexed_messages: number;
  total_indexed_bodies: number;
  archive_sync_complete: boolean;
  has_more: boolean;
}

export type SyncScope = 'inbox' | 'archive';
export type SyncStatusKind =
  | 'idle'
  | 'syncing'
  | 'paused'
  | 'rate_limited'
  | 'completed'
  | 'error';

export interface SyncState {
  account_id: string;
  scope: SyncScope;
  page_token: string | null;
  status: SyncStatusKind;
  last_successful_sync_ms: number | null;
  last_error: string | null;
  updated_at_ms: number;
}

export interface SyncOverview {
  account_id: string;
  inbox: SyncState;
  archive: SyncState;
  indexed_messages: number;
  hydrated_bodies: number;
  is_paused: boolean;
  is_offline: boolean;
  is_running: boolean;
  retry_after_ms?: number | null;
  status_message?: string | null;
}

export type SyncEvent =
  | { type: 'progress'; overview: SyncOverview }
  | { type: 'messages_updated'; account_id: string; count: number }
  | { type: 'body_hydrated'; account_id: string; message_id: string }
  | { type: 'error'; account_id: string; message: string }
  | { type: 'paused'; account_id: string }
  | { type: 'resumed'; account_id: string };

export interface AppBootstrap {
  accounts: Account[];
  provider_configured: boolean;
}
