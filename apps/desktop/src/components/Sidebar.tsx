import React from 'react';
import type { Account, MailboxFolder, SyncOverview } from '../types/mail';
import {
  AlertIcon,
  ArchiveIcon,
  FileIcon,
  InboxIcon,
  MailLogo,
  MoonIcon,
  SearchIcon,
  SendIcon,
  StarIcon,
  SunIcon,
  TrashIcon,
} from './Icons';

interface SidebarProps {
  activeFolder: MailboxFolder;
  onSelectFolder: (folder: MailboxFolder) => void;
  inboxUnreadCount: number;
  account: Account;
  syncOverview: SyncOverview | null;
  theme: 'dark' | 'light';
  onToggleTheme: () => void;
  onOpenSearch: () => void;
  onPauseSync: () => void;
  onResumeSync: () => void;
  onDisconnect: () => void;
  mobileOpen?: boolean;
  onCloseMobile?: () => void;
}

const PRIMARY_FOLDERS: Array<{
  id: MailboxFolder;
  label: string;
  icon: React.FC<{ size?: number }>;
}> = [
  { id: 'inbox', label: 'Inbox', icon: InboxIcon },
  { id: 'starred', label: 'Starred', icon: StarIcon },
];

const MAILBOX_FOLDERS: Array<{
  id: MailboxFolder;
  label: string;
  icon: React.FC<{ size?: number }>;
}> = [
  { id: 'sent', label: 'Sent', icon: SendIcon },
  { id: 'drafts', label: 'Drafts', icon: FileIcon },
];

const STORAGE_FOLDERS: Array<{
  id: MailboxFolder;
  label: string;
  icon: React.FC<{ size?: number }>;
}> = [
  { id: 'archive', label: 'Archive', icon: ArchiveIcon },
  { id: 'spam', label: 'Spam', icon: AlertIcon },
  { id: 'trash', label: 'Trash', icon: TrashIcon },
];

export const Sidebar: React.FC<SidebarProps> = ({
  activeFolder,
  onSelectFolder,
  inboxUnreadCount,
  account,
  syncOverview,
  theme,
  onToggleTheme,
  onOpenSearch,
  onPauseSync,
  onResumeSync,
  onDisconnect,
  mobileOpen = false,
  onCloseMobile,
}) => {
  const archiveDone = syncOverview?.archive.status === 'completed';
  const inboxDone = syncOverview?.inbox.status === 'completed';
  const isRateLimited =
    syncOverview?.inbox.status === 'rate_limited' ||
    syncOverview?.archive.status === 'rate_limited';
  const isPaused = Boolean(syncOverview?.is_paused);
  const isRunning = Boolean(syncOverview?.is_running);
  const isOffline = Boolean(syncOverview?.is_offline);
  const hasError =
    syncOverview?.inbox.status === 'error' || syncOverview?.archive.status === 'error';

  let syncLabel = 'Synced';
  let statusTone: 'ok' | 'syncing' | 'paused' | 'offline' | 'error' = 'ok';
  if (isOffline) {
    syncLabel = 'Offline';
    statusTone = 'offline';
  } else if (isRateLimited) {
    syncLabel = 'Retrying shortly';
    statusTone = 'paused';
  } else if (isPaused) {
    syncLabel = 'Paused';
    statusTone = 'paused';
  } else if (hasError && !isRunning) {
    syncLabel = 'Sync issue';
    statusTone = 'error';
  } else if (isRunning) {
    syncLabel = 'Syncing…';
    statusTone = 'syncing';
  } else if (archiveDone) {
    syncLabel = 'Synced';
  } else if (inboxDone) {
    syncLabel = 'Inbox synced';
  }

  const handleSelect = (folder: MailboxFolder) => {
    onSelectFolder(folder);
    onCloseMobile?.();
  };

  const renderFolderBtn = (item: {
    id: MailboxFolder;
    label: string;
    icon: React.FC<{ size?: number }>;
  }) => {
    const Icon = item.icon;
    const active = activeFolder === item.id;
    return (
      <button
        key={item.id}
        type="button"
        className={`nav-item ${active ? 'active' : ''}`}
        onClick={() => handleSelect(item.id)}
        aria-current={active ? 'page' : undefined}
      >
        <Icon size={15} />
        <span className="nav-label">{item.label}</span>
        {item.id === 'inbox' && inboxUnreadCount > 0 && (
          <span className="nav-count" aria-label={`${inboxUnreadCount} unread`}>
            {inboxUnreadCount}
          </span>
        )}
      </button>
    );
  };

  return (
    <aside
      className={`sidebar ${mobileOpen ? 'mobile-open' : ''}`}
      aria-label="Mail folders"
    >
      <div className="sidebar-top">
        <div className="brand" title={account.email}>
          <MailLogo size={20} />
        </div>
        <button
          type="button"
          className="toolbar-icon-btn"
          aria-label="Focus search"
          title="Search (/)"
          onClick={() => {
            onOpenSearch();
            onCloseMobile?.();
          }}
        >
          <SearchIcon size={15} />
        </button>
      </div>

      <nav className="nav-groups">
        <div className="nav-group">{PRIMARY_FOLDERS.map(renderFolderBtn)}</div>

        <div className="nav-group">
          <div className="nav-section-label">Mailboxes</div>
          {MAILBOX_FOLDERS.map(renderFolderBtn)}
        </div>

        <div className="nav-group">
          <div className="nav-section-label">Storage</div>
          {STORAGE_FOLDERS.map(renderFolderBtn)}
        </div>
      </nav>

      <div className="sidebar-footer">
        {syncOverview && (
          <div className="sync-meta-row" data-testid="sync-card">
            <span className="sync-meta-count">
              {syncOverview.indexed_messages.toLocaleString()} messages
            </span>
            {isPaused ? (
              <button type="button" className="link-btn" onClick={onResumeSync}>
                Resume
              </button>
            ) : (
              <button type="button" className="link-btn" onClick={onPauseSync}>
                Pause
              </button>
            )}
          </div>
        )}

        <div className="sidebar-bottom-bar">
          <button
            type="button"
            className="sidebar-icon-btn"
            aria-label={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
            title={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
            onClick={onToggleTheme}
          >
            {theme === 'dark' ? <SunIcon size={15} /> : <MoonIcon size={15} />}
          </button>

          <button
            type="button"
            className={`status-indicator ${statusTone}`}
            data-testid="sync-status-pill"
            title={`${account.email} — Click to disconnect`}
            onClick={onDisconnect}
          >
            <span className="status-dot" aria-hidden="true" />
            <span>{syncLabel}</span>
          </button>
        </div>
      </div>
    </aside>
  );
};
