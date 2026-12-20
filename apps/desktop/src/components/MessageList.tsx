import React from 'react';
import type { MailboxFolder, MessageSummary, SearchResult } from '../types/mail';
import {
  formatDisplaySubject,
  formatSenderName,
  formatShortTimestamp,
} from '../utils/format';
import { PaperclipIcon, StarIcon } from './Icons';

interface MessageListProps {
  activeFolder: MailboxFolder;
  messages: MessageSummary[];
  selectedMessageId: string | null;
  onSelectMessage: (summary: MessageSummary) => void;
  isLoading: boolean;
  isLoadingMore: boolean;
  hasMore: boolean;
  onLoadMore: () => void;
  searchQuery: string;
  searchResult: SearchResult | null;
  error: string | null;
  isOffline: boolean;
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
  searchQuery,
  searchResult,
  error,
  isOffline,
}) => {
  const isSearching = searchQuery.trim().length > 0;
  const title = isSearching ? `Search results` : FOLDER_LABELS[activeFolder];

  return (
    <section className="list-pane" aria-label="Message list">
      <div className="list-header">
        <span>{title}</span>
        <span>
          {isSearching
            ? `${messages.length}${searchResult?.has_more ? '+' : ''} match${messages.length === 1 ? '' : 'es'}`
            : `${messages.length}${hasMore ? '+' : ''}`}
        </span>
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
        ) : messages.length === 0 ? (
          <div className="center-state">
            <h3>{isSearching ? 'No matching messages' : `No messages in ${FOLDER_LABELS[activeFolder]}`}</h3>
            <p>
              {isSearching
                ? 'Try a different keyword or wait for more archive bodies to finish indexing.'
                : 'Synced messages for this folder will appear here automatically.'}
            </p>
          </div>
        ) : (
          <>
            {messages.map((msg) => {
              const selected = msg.id === selectedMessageId;
              return (
                <button
                  key={msg.id}
                  type="button"
                  role="option"
                  aria-selected={selected}
                  className={`msg-row ${msg.is_read ? '' : 'unread'} ${selected ? 'selected' : ''}`}
                  onClick={() => onSelectMessage(msg)}
                >
                  <div className="msg-row-top">
                    {!msg.is_read && <span className="unread-dot" aria-label="Unread" />}
                    <span className="msg-sender">{formatSenderName(msg.sender)}</span>
                    <span className="msg-time">
                      {formatShortTimestamp(msg.internal_date_ms)}
                    </span>
                  </div>
                  <div className="msg-subject-row">
                    <span className="msg-subject">{formatDisplaySubject(msg.subject)}</span>
                    <span className="msg-icons">
                      {msg.has_attachments && (
                        <PaperclipIcon size={12} />
                      )}
                      {msg.is_starred && (
                        <span className="starred" aria-label="Starred">
                          <StarIcon size={12} filled />
                        </span>
                      )}
                    </span>
                  </div>
                  <div className="msg-snippet">{msg.snippet || ' '}</div>
                </button>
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
