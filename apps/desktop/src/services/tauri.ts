import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  Account,
  AppBootstrap,
  MailboxFolder,
  Message,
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
  getSyncStatus: (accountId) => invoke<SyncOverview>('get_sync_status', { accountId }),
  triggerSync: (accountId) => invoke<SyncOverview>('trigger_sync', { accountId }),
  pauseSync: (accountId) => invoke<SyncOverview>('pause_sync', { accountId }),
  resumeSync: (accountId) => invoke<SyncOverview>('resume_sync', { accountId }),
  openExternalUrl: (rawUrl) => invoke<void>('open_external_url', { rawUrl }),
  onSyncEvent: (handler) =>
    listen<SyncEvent>('rustymail://sync', (evt) => handler(evt.payload)),
};
