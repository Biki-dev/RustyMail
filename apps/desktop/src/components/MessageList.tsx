import React, { useEffect, useMemo, useRef, useState } from 'react';
import type { MailboxFolder, MessageSummary, SearchResult } from '../types/mail';
import {
  formatDisplaySubject,
  formatSenderName,
  formatShortTimestamp,
  getAvatarPalette,
  getInitials,
  getLabelPalette,
  groupMessagesByDate,
} from '../utils/format';
import {
  CheckCircleIcon,
  CheckIcon,
  ChevronDownIcon,
  ChevronRightIcon,
  FilterIcon,
  MenuIcon,
  PaneRightIcon,
  RefreshIcon,
  SearchIcon,
  SlidersIcon,
  StarIcon,
  TagIcon,
  XIcon,
} from './Icons';
import { LabelEditorPopover } from './LabelEditorPopover';

export type ReadFilter = 'all' | 'unread';
export type SortOrder = 'newest' | 'oldest';

interface MessageListProps {
  activeFolder: MailboxFolder;
  messages: MessageSummary[];
  selectedMessageId: string | null;
  onSelectMessage: (summary: MessageSummary) => void;
  isLoading: boolean;
  isLoadingMore: boolean;
  hasMore: boolean;
  onLoadMore: () => void;
  searchInputRef: React.RefObject<HTMLInputElement | null>;
  searchQuery: string;
  onSearchChange: (q: string) => void;
  onClearSearch: () => void;
  searchResult: SearchResult | null;
  error: string | null;
  isOffline: boolean;
  isSyncing: boolean;
  onRefresh: () => void;
  readingPaneOpen: boolean;
  onToggleReadingPane: () => void;
  onOpenMobileSidebar: () => void;
  availableLabels: string[];
  onToggleMessageLabel: (messageId: string, label: string) => void;
  onCreateLabel: (name: string, targetMessageId?: string) => void;
  onDeleteLabel: (label: string) => void;
  listWidth?: number | null;
}

const FOLDER_LABELS: Record<MailboxFolder, string> = {
  inbox: 'Inbox',
  starred: 'Starred',
  sent: 'Sent',
  drafts: 'Drafts',
  archive: 'Archive',
  spam: 'Spam',
  trash: 'Trash',
};

export const MessageList: React.FC<MessageListProps> = ({
  activeFolder,
  messages,
  selectedMessageId,
  onSelectMessage,
  isLoading,
  isLoadingMore,
  hasMore,
  onLoadMore,
  searchInputRef,
  searchQuery,
  onSearchChange,
  onClearSearch,
  searchResult,
  error,
  isOffline,
  isSyncing,
  onRefresh,
  readingPaneOpen,
  onToggleReadingPane,
  onOpenMobileSidebar,
  availableLabels,
  onToggleMessageLabel,
  onCreateLabel,
  onDeleteLabel,
  listWidth,
}) => {
  const [readFilter, setReadFilter] = useState<ReadFilter>('all');
  const [labelFilter, setLabelFilter] = useState<string | null>(null);
  const [sortOrder, setSortOrder] = useState<SortOrder>('newest');
  const [showPreviews, setShowPreviews] = useState(false);
  const [searchOpen, setSearchOpen] = useState(false);

  const [filterOpen, setFilterOpen] = useState(false);
  const [displayOpen, setDisplayOpen] = useState(false);
  const [labelEditorMsgId, setLabelEditorMsgId] = useState<string | null>(null);
  const [collapsedGroups, setCollapsedGroups] = useState<Record<string, boolean>>({});
  const [isCompactWidth, setIsCompactWidth] = useState(false);

  const listPaneRef = useRef<HTMLElement | null>(null);
  const toolbarRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const el = listPaneRef.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const updateWidth = (width: number) => {
      if (width > 0) {
        setIsCompactWidth(width < 340);
      }
    };
    const obs = new ResizeObserver((entries) => {
      for (const entry of entries) {
        updateWidth(entry.contentRect.width);
      }
    });
    obs.observe(el);
    return () => obs.disconnect();
  }, []);

  useEffect(() => {
    const onDocClick = (e: MouseEvent) => {
      if (toolbarRef.current && !toolbarRef.current.contains(e.target as Node)) {
        setFilterOpen(false);
        setDisplayOpen(false);
      }
      setLabelEditorMsgId(null);
    };
    document.addEventListener('click', onDocClick);
    return () => document.removeEventListener('click', onDocClick);
  }, []);

  const isSearching = searchQuery.trim().length > 0;
  const showInlineSearch = !isCompactWidth || isSearching;
  const title = isSearching ? 'Search results' : FOLDER_LABELS[activeFolder];

  const visibleMessages = useMemo(() => {
    let list = messages.filter((msg) => {
      if (readFilter === 'unread' && msg.is_read) return false;
      if (labelFilter) {
        const labels = msg.custom_labels ?? [];
        if (!labels.some((l) => l.toLowerCase() === labelFilter.toLowerCase())) {
          return false;
        }
      }
      return true;
    });

    if (sortOrder === 'oldest') {
      list = [...list].sort((a, b) => a.internal_date_ms - b.internal_date_ms);
    }
    return list;
  }, [messages, readFilter, labelFilter, sortOrder]);

  const dateGroups = useMemo(
    () => groupMessagesByDate(visibleMessages),
    [visibleMessages],
  );

  const hasActiveFilters = readFilter !== 'all' || labelFilter !== null;

  const toggleGroup = (key: string) => {
    setCollapsedGroups((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  return (
    <section
      ref={listPaneRef}
      className={`list-pane ${readingPaneOpen ? '' : 'expanded'} ${isCompactWidth ? 'compact-width' : ''}`}
      style={readingPaneOpen && listWidth ? { width: `${listWidth}px` } : undefined}
      aria-label="Message list"
    >
      <div className="pane-header list-pane-header" ref={toolbarRef}>
        <div className="pane-header-left">
          <button
            type="button"
            className="toolbar-icon-btn mobile-only-btn"
            aria-label="Open folders"
            onClick={onOpenMobileSidebar}
          >
            <MenuIcon size={16} />
          </button>
          <h2 className="pane-title">{title}</h2>
          {hasActiveFilters && (
            <span className="active-filter-badge" title="Filters active">
              Filtered
            </span>
          )}
        </div>

        {showInlineSearch && (
          <div className={`inline-search ${searchOpen || isSearching ? 'open' : ''}`}>
            <SearchIcon size={14} />
            <input
              ref={searchInputRef}
              type="search"
              className="inline-search-input"
              placeholder="Search mail…"
              aria-label="Search local emails"
              value={searchQuery}
              onFocus={() => setSearchOpen(true)}
              onBlur={() => {
                if (!searchQuery) setSearchOpen(false);
              }}
              onChange={(e) => onSearchChange(e.target.value)}
            />
            {isSearching && (
              <button
                type="button"
                className="search-clear-btn"
                aria-label="Clear search"
                onClick={onClearSearch}
              >
                <XIcon size={12} />
              </button>
            )}
          </div>
        )}

        <div className="pane-header-actions">
          <div className="popover-anchor">
            <button
              type="button"
              className={`toolbar-icon-btn ${filterOpen || hasActiveFilters ? 'active' : ''}`}
              aria-label="Filter messages"
              aria-expanded={filterOpen}
              title="Filter"
              onClick={(e) => {
                e.stopPropagation();
                setFilterOpen((v) => !v);
                setDisplayOpen(false);
              }}
            >
              <FilterIcon size={15} />
            </button>

            {filterOpen && (
              <div
                className="popover filter-popover"
                role="dialog"
                aria-label="Filters"
                onClick={(e) => e.stopPropagation()}
              >
                <div className="popover-header">
                  <span className="popover-title-row">
                    <FilterIcon size={13} />
                    <span>Filters</span>
                  </span>
                  <button
                    type="button"
                    className="popover-close-btn"
                    aria-label="Close filters"
                    onClick={() => setFilterOpen(false)}
                  >
                    <XIcon size={14} />
                  </button>
                </div>

                <div className="filter-popover-scroll">
                  <div className="popover-section">
                    <div className="popover-section-label">Read status</div>
                    <button
                      type="button"
                      className="popover-option"
                      role="radio"
                      aria-checked={readFilter === 'all'}
                      onClick={() => setReadFilter('all')}
                    >
                      <span>All messages</span>
                      <span className={`radio-dot ${readFilter === 'all' ? 'checked' : ''}`} />
                    </button>
                    <button
                      type="button"
                      className="popover-option"
                      role="radio"
                      aria-checked={readFilter === 'unread'}
                      onClick={() => setReadFilter('unread')}
                    >
                      <span>Unread only</span>
                      <span className={`radio-dot ${readFilter === 'unread' ? 'checked' : ''}`} />
                    </button>
                  </div>

                  <div className="popover-section">
                    <div className="popover-section-label">Label</div>
                    <button
                      type="button"
                      className="popover-option"
                      role="radio"
                      aria-checked={labelFilter === null}
                      onClick={() => setLabelFilter(null)}
                    >
                      <span>All labels</span>
                      <span className={`radio-dot ${labelFilter === null ? 'checked' : ''}`} />
                    </button>
                    {availableLabels.map((lbl) => {
                      const palette = getLabelPalette(lbl);
                      const checked = labelFilter === lbl;
                      return (
                        <button
                          key={lbl}
                          type="button"
                          className="popover-option"
                          role="radio"
                          aria-checked={checked}
                          onClick={() => setLabelFilter(lbl)}
                        >
                          <span
                            className="label-chip"
                            style={{ backgroundColor: palette.bg, color: palette.fg }}
                          >
                            {lbl}
                          </span>
                          <span className={`radio-dot ${checked ? 'checked' : ''}`} />
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="popover-footer">
                  <span className="popover-count">
                    {visibleMessages.length} message{visibleMessages.length === 1 ? '' : 's'}
                  </span>
                  <button
                    type="button"
                    className="link-btn"
                    onClick={() => {
                      setReadFilter('all');
                      setLabelFilter(null);
                    }}
                  >
                    Reset
                  </button>
                </div>
              </div>
            )}
          </div>

          <div className="popover-anchor">
            <button
              type="button"
              className={`toolbar-icon-btn ${displayOpen ? 'active' : ''}`}
              aria-label="Display options"
              aria-expanded={displayOpen}
              title="Display"
              onClick={(e) => {
                e.stopPropagation();
                setDisplayOpen((v) => !v);
                setFilterOpen(false);
              }}
            >
              <SlidersIcon size={15} />
            </button>

            {displayOpen && (
              <div
                className="popover display-popover"
                role="menu"
                aria-label="Display options"
                onClick={(e) => e.stopPropagation()}
              >
                <button
                  type="button"
                  className="popover-option"
                  role="menuitemradio"
                  aria-checked={sortOrder === 'newest'}
                  onClick={() => {
                    setSortOrder('newest');
                    setDisplayOpen(false);
                  }}
                >
                  <span>Newest first</span>
                  {sortOrder === 'newest' && <CheckIcon size={14} />}
                </button>
                <button
                  type="button"
                  className="popover-option"
                  role="menuitemradio"
                  aria-checked={sortOrder === 'oldest'}
                  onClick={() => {
                    setSortOrder('oldest');
                    setDisplayOpen(false);
                  }}
                >
                  <span>Oldest first</span>
                  {sortOrder === 'oldest' && <CheckIcon size={14} />}
                </button>
                <button
                  type="button"
                  className="popover-option"
                  role="menuitemcheckbox"
                  aria-checked={showPreviews}
                  onClick={() => setShowPreviews((v) => !v)}
                >
                  <span>Show previews</span>
                  {showPreviews && <CheckIcon size={14} />}
                </button>
              </div>
            )}
          </div>

          <button
            type="button"
            className="toolbar-icon-btn desktop-only-btn"
            aria-label={readingPaneOpen ? 'Collapse reading pane' : 'Expand reading pane'}
            title={readingPaneOpen ? 'Collapse reading pane (\\)' : 'Expand reading pane (\\)'}
            onClick={onToggleReadingPane}
          >
            <PaneRightIcon size={15} />
          </button>

          <button
            type="button"
            className="toolbar-icon-btn"
            aria-label="Refresh"
            title="Sync now"
            onClick={onRefresh}
            disabled={isSyncing || isOffline}
          >
            <RefreshIcon size={14} spinning={isSyncing} />
          </button>
        </div>
      </div>

      {isOffline && (
        <div className="list-banner warning" role="status">
          Offline — showing locally cached messages.
        </div>
      )}

      {isSearching && searchResult && !searchResult.archive_sync_complete && (
        <div className="list-banner warning" role="status">
          Archive indexing in progress ({searchResult.total_indexed_messages.toLocaleString()}{' '}
          messages, {searchResult.total_indexed_bodies.toLocaleString()} bodies indexed).
          Results cover local data only.
        </div>
      )}

      {error && (
        <div className="list-banner error" role="alert">
          {error}
        </div>
      )}

      <div className="list-scroll" role="listbox" aria-label={title}>
        {isLoading ? (
          Array.from({ length: 8 }).map((_, idx) => (
            <div className="skeleton-row" key={idx} aria-hidden="true">
              <div className="skeleton-line" style={{ width: '48%' }} />
              <div className="skeleton-line" style={{ width: '78%' }} />
              <div className="skeleton-line" style={{ width: '92%' }} />
            </div>
          ))
        ) : visibleMessages.length === 0 ? (
          <div className="center-state">
            <h3>
              {isSearching
                ? 'No matching messages'
                : hasActiveFilters
                  ? 'No messages match these filters'
                  : `No messages in ${FOLDER_LABELS[activeFolder]}`}
            </h3>
            <p>
              {isSearching
                ? 'Try a different keyword or wait for more archive bodies to finish indexing.'
                : hasActiveFilters
                  ? 'Clear your active filters to see all messages.'
                  : 'Synced messages for this folder will appear here automatically.'}
            </p>
          </div>
        ) : (
          <>
            {dateGroups.map((group) => {
              const isCollapsed = Boolean(collapsedGroups[group.key]);
              return (
                <div key={group.key} className="date-group">
                  <button
                    type="button"
                    className="date-group-header"
                    aria-expanded={!isCollapsed}
                    onClick={() => toggleGroup(group.key)}
                  >
                    <span className="date-group-title">
                      {isCollapsed ? (
                        <ChevronRightIcon size={13} />
                      ) : (
                        <ChevronDownIcon size={13} />
                      )}
                      <span>{group.label}</span>
                    </span>
                    <span className="date-group-count">{group.items.length}</span>
                  </button>

                  {!isCollapsed &&
                    group.items.map((msg) => {
                      const selected = msg.id === selectedMessageId;
                      const avatarPalette = getAvatarPalette(msg.sender);
                      const msgLabels = msg.custom_labels ?? [];
                      const firstLabelPalette =
                        msgLabels.length > 0 ? getLabelPalette(msgLabels[0]) : null;
                      const editorOpen = labelEditorMsgId === msg.id;

                      return (
                        <div
                          key={msg.id}
                          role="option"
                          tabIndex={0}
                          aria-selected={selected}
                          className={`msg-row ${msg.is_read ? '' : 'unread'} ${selected ? 'selected' : ''}`}
                          onClick={() => onSelectMessage(msg)}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter' || e.key === ' ') {
                              e.preventDefault();
                              onSelectMessage(msg);
                            }
                          }}
                        >
                          <div className="msg-avatar-wrap">
                            {!msg.is_read && (
                              <span className="unread-dot" aria-label="Unread" />
                            )}
                            <div
                              className="msg-avatar"
                              style={{
                                backgroundColor: avatarPalette.bg,
                                color: avatarPalette.fg,
                              }}
                              aria-hidden="true"
                            >
                              {getInitials(msg.sender)}
                            </div>
                          </div>

                          <div className="msg-main">
                            <div className="msg-top-line">
                              <span className="msg-subject">
                                {formatDisplaySubject(msg.subject)}
                              </span>

                              <div
                                className="msg-labels-inline"
                                onClick={(e) => e.stopPropagation()}
                              >
                                {msgLabels.length > 0 ? (
                                  readingPaneOpen ? (
                                    <button
                                      type="button"
                                      className="label-count-badge"
                                      style={
                                        firstLabelPalette
                                          ? {
                                              backgroundColor: firstLabelPalette.bg,
                                              color: firstLabelPalette.fg,
                                            }
                                          : undefined
                                      }
                                      title={msgLabels.join(', ')}
                                      onClick={() =>
                                        setLabelEditorMsgId(editorOpen ? null : msg.id)
                                      }
                                    >
                                      +{msgLabels.length}
                                    </button>
                                  ) : (
                                    <div
                                      className="msg-chips-scroll"
                                      onClick={() =>
                                        setLabelEditorMsgId(editorOpen ? null : msg.id)
                                      }
                                    >
                                      {msgLabels.map((lbl) => {
                                        const pal = getLabelPalette(lbl);
                                        return (
                                          <span
                                            key={lbl}
                                            className="label-chip"
                                            style={{
                                              backgroundColor: pal.bg,
                                              color: pal.fg,
                                            }}
                                          >
                                            {lbl}
                                          </span>
                                        );
                                      })}
                                    </div>
                                  )
                                ) : (
                                  <button
                                    type="button"
                                    className="add-label-dashed"
                                    onClick={() =>
                                      setLabelEditorMsgId(editorOpen ? null : msg.id)
                                    }
                                  >
                                    <TagIcon size={11} />
                                    <span>Add label</span>
                                  </button>
                                )}

                                {editorOpen && (
                                  <LabelEditorPopover
                                    availableLabels={availableLabels}
                                    selectedLabels={msgLabels}
                                    onToggleLabel={(lbl) =>
                                      onToggleMessageLabel(msg.id, lbl)
                                    }
                                    onCreateLabel={(name) =>
                                      onCreateLabel(name, msg.id)
                                    }
                                    onDeleteLabel={onDeleteLabel}
                                    onClose={() => setLabelEditorMsgId(null)}
                                  />
                                )}
                              </div>
                            </div>

                            <div className="msg-sender-line">
                              <span className="msg-sender">
                                {formatSenderName(msg.sender)}
                              </span>
                            </div>

                            {showPreviews && msg.snippet && (
                              <div className="msg-snippet">{msg.snippet}</div>
                            )}
                          </div>

                          <div className="msg-right">
                            <span className="msg-status-icon">
                              {msg.is_starred ? (
                                <span className="starred" aria-label="Starred">
                                  <StarIcon size={13} filled />
                                </span>
                              ) : msg.is_read ? (
                                <span className="read-check" aria-label="Read">
                                  <CheckCircleIcon size={13} />
                                </span>
                              ) : (
                                <span className="unread-ring" aria-hidden="true" />
                              )}
                            </span>
                            <span className="msg-time">
                              {formatShortTimestamp(msg.internal_date_ms)}
                            </span>
                          </div>
                        </div>
                      );
                    })}
                </div>
              );
            })}

            {!isSearching && hasMore && (
              <div className="load-more-wrap">
                <button
                  type="button"
                  className="btn-secondary"
                  onClick={onLoadMore}
                  disabled={isLoadingMore}
                >
                  {isLoadingMore ? 'Loading…' : 'Load more'}
                </button>
              </div>
            )}
          </>
        )}
      </div>
    </section>
  );
};
