import React from 'react';
import type { Account, MailboxFolder, SyncOverview } from '../types/mail';
import {
  AlertIcon,
  ArchiveIcon,
  FileIcon,
  InboxIcon,
  MailLogo,
  MoonIcon,
  PenIcon,
  SendIcon,
  StarIcon,
  SunIcon,
  TrashIcon,
} from './Icons';

interface SidebarProps {
  activeFolder: MailboxFolder;
  onSelectFolder: (folder: MailboxFolder) => void;
  account: Account;
  syncOverview: SyncOverview | null;
  theme: 'dark' | 'light';
  onToggleTheme: () => void;
  onPauseSync: () => void;
  onResumeSync: () => void;
  onDisconnect: () => void;
}

const FOLDERS: { id: MailboxFolder; label: string; icon: React.ReactNode }[] = [
  { id: 'inbox', label: 'Inbox', icon: <InboxIcon size={15} /> },
  { id: 'starred', label: 'Starred', icon: <StarIcon size={15} /> },
  { id: 'sent', label: 'Sent', icon: <SendIcon size={15} /> },
  { id: 'drafts', label: 'Drafts', icon: <FileIcon size={15} /> },
  { id: 'archive', label: 'Archive', icon: <ArchiveIcon size={15} /> },
  { id: 'spam', label: 'Spam', icon: <AlertIcon size={15} /> },
  { id: 'trash', label: 'Trash', icon: <TrashIcon size={15} /> },
];

export const Sidebar: React.FC<SidebarProps> = ({
  activeFolder,
  onSelectFolder,
  account,
  syncOverview,
  theme,
  onToggleTheme,
  onPauseSync,
  onResumeSync,
  onDisconnect,
}) => {
  const archiveDone = syncOverview?.archive.status === 'completed';
  const inboxDone = syncOverview?.inbox.status === 'completed';
  const isRateLimited =
    syncOverview?.inbox.status === 'rate_limited' ||
    syncOverview?.archive.status === 'rate_limited';
  const isPaused = Boolean(syncOverview?.is_paused);
  const isRunning = Boolean(syncOverview?.is_running);

  let syncLabel = 'Local cache ready';
  if (syncOverview?.is_offline) {
    syncLabel = 'Offline — cached mode';
  } else if (isRateLimited) {
    syncLabel =
      syncOverview?.status_message ??
      'Archive synchronization paused due to rate limiting. Retrying shortly.';
  } else if (isPaused) {
    syncLabel = 'Sync paused';
  } else if (isRunning) {
    syncLabel = 'Syncing mailbox…';
  } else if (syncOverview?.archive.status === 'error') {
    syncLabel = 'Sync error';
  } else if (archiveDone) {
    syncLabel = 'Archive indexed';
  } else if (inboxDone) {
    syncLabel = 'Inbox synced';
  }

  return (
    <aside className="sidebar" aria-label="Mailbox navigation">
      <div className="brand-row">
        <div className="brand-name">
          <MailLogo size={20} />
          <span>RustyMail</span>
        </div>
        <button
          type="button"
          className="icon-btn"
          onClick={onToggleTheme}
          aria-label={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
          title={theme === 'dark' ? 'Switch to light theme' : 'Switch to dark theme'}
        >
          {theme === 'dark' ? <SunIcon size={15} /> : <MoonIcon size={15} />}
        </button>
      </div>

      <button
        type="button"
        className="compose-btn"
        disabled
        title="Composing is not available in this read-only MVP"
      >
        <PenIcon size={14} />
        <span>Compose (read-only)</span>
      </button>

      <nav className="nav-list">
        {FOLDERS.map((item) => (
          <button
            key={item.id}
            type="button"
            className={`nav-item ${activeFolder === item.id ? 'active' : ''}`}
            onClick={() => onSelectFolder(item.id)}
            aria-current={activeFolder === item.id ? 'page' : undefined}
          >
            {item.icon}
            <span>{item.label}</span>
          </button>
        ))}
      </nav>

      <div className="sidebar-footer">
        {syncOverview && (
          <div className="sync-card" data-testid="sync-card">
            <div className="sync-card-row">
              <strong>{syncLabel}</strong>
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
            <div className="sync-card-meta">
              {syncOverview.indexed_messages.toLocaleString()} messages ·{' '}
              {syncOverview.hydrated_bodies.toLocaleString()} bodies indexed
            </div>
          </div>
        )}

        <div className="account-footer">
          <span className="account-footer-email" title={account.email}>
            {account.email}
          </span>
          <button type="button" className="disconnect-btn" onClick={onDisconnect}>
            Sign out
          </button>
        </div>
      </div>
    </aside>
  );
};
