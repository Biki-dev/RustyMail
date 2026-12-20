import React from 'react';
import type { Account, SyncOverview } from '../types/mail';
import { RefreshIcon, SearchIcon, XIcon } from './Icons';

interface HeaderProps {
  searchInputRef: React.RefObject<HTMLInputElement | null>;
  searchQuery: string;
  onSearchChange: (value: string) => void;
  onClearSearch: () => void;
  account: Account;
  syncOverview: SyncOverview | null;
  onRefresh: () => void;
}

export const Header: React.FC<HeaderProps> = ({
  searchInputRef,
  searchQuery,
  onSearchChange,
  onClearSearch,
  account,
  syncOverview,
  onRefresh,
}) => {
  const isSyncing = Boolean(syncOverview?.is_running);
  const isOffline = Boolean(syncOverview?.is_offline);
  const isRateLimited =
    syncOverview?.inbox.status === 'rate_limited' ||
    syncOverview?.archive.status === 'rate_limited';
  const hasError =
    syncOverview?.inbox.status === 'error' || syncOverview?.archive.status === 'error';
  const inboxSynced = syncOverview?.inbox.status === 'completed';
  const archiveComplete = syncOverview?.archive.status === 'completed';

  let pillClass = 'status-pill';
  let pillText = archiveComplete ? 'Synced' : inboxSynced ? 'Inbox synced' : 'Indexing…';
  if (isOffline) {
    pillClass += ' offline';
    pillText = 'Offline';
  } else if (isRateLimited) {
    pillClass += ' paused';
    pillText = 'Retrying shortly';
  } else if (hasError && !isSyncing) {
    pillClass += ' error';
    pillText = 'Sync issue';
  } else if (isSyncing) {
    pillClass += ' syncing';
    pillText = 'Syncing…';
  } else if (syncOverview?.is_paused) {
    pillText = 'Paused';
  }

  return (
    <header className="app-header">
      <div className="search-box">
        <SearchIcon size={14} />
        <input
          ref={searchInputRef}
          type="search"
          aria-label="Search local emails"
          placeholder="Search indexed mail… (/)"
          value={searchQuery}
          onChange={(e) => onSearchChange(e.target.value)}
        />
        {searchQuery && (
          <button
            type="button"
            className="search-clear"
            onClick={onClearSearch}
            aria-label="Clear search"
          >
            <XIcon size={13} />
          </button>
        )}
      </div>

      <div className="header-spacer" />

      <div className={pillClass} data-testid="sync-status-pill">
        <span className="status-dot" />
        <span>{pillText}</span>
      </div>

      <span className="account-chip" title={account.email}>
        {account.email}
      </span>

      <button
        type="button"
        className="icon-btn"
        onClick={onRefresh}
        disabled={isSyncing}
        aria-label="Refresh mailbox"
        title="Refresh mailbox (r)"
      >
        <RefreshIcon size={15} spinning={isSyncing} />
      </button>
    </header>
  );
};
