import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  Account,
  AppBootstrap,
  MailboxFolder,
  Message,
  MessageLabel,
  MessagePage,
  PageCursor,
  SearchResult,
  SyncEvent,
  SyncOverview,
} from '../types/mail';

export interface MailClient {
  getBootstrap(): Promise<AppBootstrap>;
  connectGmailAccount(): Promise<Account>;
  disconnectAccount(accountId: string): Promise<void>;
  listMessages(
    accountId: string,
    folder: MailboxFolder,
    limit?: number,
    cursor?: PageCursor | null,
  ): Promise<MessagePage>;
  getMessage(
    accountId: string,
    messageId: string,
    fetchIfMissing?: boolean,
  ): Promise<Message>;
  searchMessages(
    accountId: string,
    query: string,
    limit?: number,
  ): Promise<SearchResult>;
  setMessageRead?(accountId: string, messageId: string, isRead: boolean): Promise<void>;
  setMessageStarred?(accountId: string, messageId: string, isStarred: boolean): Promise<void>;
  moveMessageFolder?(accountId: string, messageId: string, target: MailboxFolder): Promise<void>;
  listLabels?(accountId: string): Promise<MessageLabel[]>;
  createLabel?(accountId: string, name: string, color?: string): Promise<MessageLabel>;
  deleteLabel?(accountId: string, name: string): Promise<void>;
  setMessageLabels?(accountId: string, messageId: string, labels: string[]): Promise<string[]>;
  getSyncStatus(accountId: string): Promise<SyncOverview>;
  triggerSync(accountId: string): Promise<SyncOverview>;
  pauseSync(accountId: string): Promise<SyncOverview>;
  resumeSync(accountId: string): Promise<SyncOverview>;
  openExternalUrl(rawUrl: string): Promise<void>;
  onSyncEvent(handler: (event: SyncEvent) => void): Promise<UnlistenFn>;
}

export const tauriMailClient: MailClient = {
  getBootstrap: () => invoke<AppBootstrap>('get_bootstrap'),
  connectGmailAccount: () => invoke<Account>('connect_gmail_account'),
  disconnectAccount: (accountId) =>
    invoke<void>('disconnect_account', { accountId }),
  listMessages: (accountId, folder, limit = 50, cursor = null) =>
    invoke<MessagePage>('list_messages', { accountId, folder, limit, cursor }),
  getMessage: (accountId, messageId, fetchIfMissing = true) =>
    invoke<Message>('get_message', { accountId, messageId, fetchIfMissing }),
  searchMessages: (accountId, query, limit = 100) =>
    invoke<SearchResult>('search_messages', { accountId, query, limit }),
  setMessageRead: (accountId, messageId, isRead) =>
    invoke<void>('set_message_read', { accountId, messageId, isRead }),
  setMessageStarred: (accountId, messageId, isStarred) =>
    invoke<void>('set_message_starred', { accountId, messageId, isStarred }),
  moveMessageFolder: (accountId, messageId, target) =>
    invoke<void>('move_message_folder', { accountId, messageId, target }),
  listLabels: (accountId) => invoke<MessageLabel[]>('list_labels', { accountId }),
  createLabel: (accountId, name, color) =>
    invoke<MessageLabel>('create_label', { accountId, name, color }),
  deleteLabel: (accountId, name) => invoke<void>('delete_label', { accountId, name }),
  setMessageLabels: (accountId, messageId, labels) =>
    invoke<string[]>('set_message_labels', { accountId, messageId, labels }),
  getSyncStatus: (accountId) => invoke<SyncOverview>('get_sync_status', { accountId }),
  triggerSync: (accountId) => invoke<SyncOverview>('trigger_sync', { accountId }),
  pauseSync: (accountId) => invoke<SyncOverview>('pause_sync', { accountId }),
  resumeSync: (accountId) => invoke<SyncOverview>('resume_sync', { accountId }),
  openExternalUrl: (rawUrl) => invoke<void>('open_external_url', { rawUrl }),
  onSyncEvent: (handler) =>
    listen<SyncEvent>('rustymail://sync', (evt) => handler(evt.payload)),
};
