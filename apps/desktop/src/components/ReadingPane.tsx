import React, { useEffect, useRef, useState } from 'react';
import type { MailboxFolder, Message, MessageSummary } from '../types/mail';
import {
  formatBytes,
  formatDisplaySubject,
  formatFullTimestamp,
  formatSenderName,
  getAvatarPalette,
  getInitials,
  getLabelPalette,
} from '../utils/format';
import {
  ArchiveIcon,
  ChevronDownIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  ChevronUpIcon,
  ForwardIcon,
  InboxIcon,
  MailLogo,
  MoreHorizontalIcon,
  PaneRightIcon,
  PaperclipIcon,
  ReplyIcon,
  StarIcon,
  TagIcon,
  TrashIcon,
} from './Icons';
import { LabelEditorPopover } from './LabelEditorPopover';

interface ReadingPaneProps {
  activeFolder: MailboxFolder;
  selectedSummary: MessageSummary | null;
  message: Message | null;
  isLoadingBody: boolean;
  bodyError: string | null;
  isOffline: boolean;
  readingPaneOpen: boolean;
  onToggleReadingPane: () => void;
  onBackToList: () => void;
  hasPrev: boolean;
  hasNext: boolean;
  onPrevMessage: () => void;
  onNextMessage: () => void;
  onToggleStar: (summary: MessageSummary) => void;
  onToggleRead: (summary: MessageSummary) => void;
  onArchive: (summary: MessageSummary) => void;
  onTrash: (summary: MessageSummary) => void;
  onMoveToInbox: (summary: MessageSummary) => void;
  availableLabels: string[];
  onToggleMessageLabel: (messageId: string, label: string) => void;
  onCreateLabel: (name: string, targetMessageId?: string) => void;
  onDeleteLabel: (label: string) => void;
  onOpenExternalUrl: (url: string) => void;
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

const URL_REGEX = /(https?:\/\/[^\s<>"')]+|mailto:[^\s<>"')]+)/gi;

function buildSandboxedHtmlDoc(sanitizedHtml: string): string {
  return `<!doctype html>
<html>
<head>
<meta charset="utf-8" />
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src 'none'; font-src 'none'; form-action 'none';" />
<style>
  body {
    margin: 0;
    padding: 18px 20px;
    font-family: Inter, -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif;
    font-size: 14px;
    line-height: 1.6;
    color: #1f2937;
    background: #ffffff;
    word-break: break-word;
  }
  p { margin: 0 0 10px 0; }
  a { color: #5b21b6; }
  pre, code { white-space: pre-wrap; font-family: ui-monospace, monospace; font-size: 12px; }
  blockquote { margin: 8px 0; padding-left: 12px; border-left: 3px solid #e5e7eb; color: #4b5563; }
</style>
</head>
<body>${sanitizedHtml}</body>
</html>`;
}

export const ReadingPane: React.FC<ReadingPaneProps> = ({
  activeFolder,
  selectedSummary,
  message,
  isLoadingBody,
  bodyError,
  isOffline,
  readingPaneOpen,
  onToggleReadingPane,
  onBackToList,
  hasPrev,
  hasNext,
  onPrevMessage,
  onNextMessage,
  onToggleStar,
  onToggleRead,
  onArchive,
  onTrash,
  onMoveToInbox,
  availableLabels,
  onToggleMessageLabel,
  onCreateLabel,
  onDeleteLabel,
  onOpenExternalUrl,
}) => {
  const [viewMode, setViewMode] = useState<'text' | 'html'>('text');
  const [moreOpen, setMoreOpen] = useState(false);
  const [labelEditorOpen, setLabelEditorOpen] = useState(false);
  const moreRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    setViewMode('text');
    setMoreOpen(false);
    setLabelEditorOpen(false);
  }, [selectedSummary?.id]);

  useEffect(() => {
    const onDocClick = (e: MouseEvent) => {
      if (moreRef.current && !moreRef.current.contains(e.target as Node)) {
        setMoreOpen(false);
      }
      setLabelEditorOpen(false);
    };
    document.addEventListener('click', onDocClick);
    return () => document.removeEventListener('click', onDocClick);
  }, []);

  if (!selectedSummary) {
    return (
      <main className="reading-pane" aria-label="Message reader">
        <div className="pane-header reader-pane-header">
          <div className="breadcrumb">
            <InboxIcon size={14} />
            <span>{FOLDER_LABELS[activeFolder]}</span>
          </div>
          <div className="pane-header-actions">
            <button
              type="button"
              className="toolbar-icon-btn desktop-only-btn"
              aria-label={readingPaneOpen ? 'Collapse reading pane' : 'Expand reading pane'}
              onClick={onToggleReadingPane}
            >
              <PaneRightIcon size={15} />
            </button>
          </div>
        </div>
        <div className="center-state">
          <MailLogo size={32} />
          <h3>Select a message to read</h3>
          <p>Use ↑/↓ or j/k to navigate your inbox, and / to search local mail.</p>
        </div>
      </main>
    );
  }

  const summary = message?.summary ?? selectedSummary;
  const body = message?.body ?? null;
  const toRecipients = summary.recipients.filter((r) => r.kind === 'to');
  const ccRecipients = summary.recipients.filter((r) => r.kind === 'cc');
  const hasSanitizedHtml = Boolean(body?.sanitized_html_body);
  const avatarPalette = getAvatarPalette(summary.sender);
  const msgLabels = summary.custom_labels ?? [];

  const renderPlainTextWithLinks = (text: string) => {
    const paragraphs = text.split(/\n{2,}/);
    return paragraphs.map((para, pIdx) => {
      const parts = para.split(URL_REGEX);
      return (
        <p key={pIdx} className="body-paragraph">
          {parts.map((part, idx) => {
            if (URL_REGEX.test(part)) {
              URL_REGEX.lastIndex = 0;
              return (
                <a
                  key={idx}
                  href={part}
                  onClick={(e) => {
                    e.preventDefault();
                    onOpenExternalUrl(part);
                  }}
                >
                  {part}
                </a>
              );
            }
            return <React.Fragment key={idx}>{part}</React.Fragment>;
          })}
        </p>
      );
    });
  };

  const handleReplyOrForward = (mode: 'reply' | 'forward') => {
    const prefix = mode === 'reply' ? 'Re: ' : 'Fwd: ';
    const subj = encodeURIComponent(`${prefix}${formatDisplaySubject(summary.subject)}`);
    const to = mode === 'reply' ? encodeURIComponent(summary.sender.email) : '';
    onOpenExternalUrl(`mailto:${to}?subject=${subj}`);
  };

  return (
    <main className="reading-pane" aria-label="Message reader">
      <div className="pane-header reader-pane-header">
        <div className="breadcrumb">
          <button
            type="button"
            className="toolbar-icon-btn mobile-only-btn"
            aria-label="Back to list"
            onClick={onBackToList}
          >
            <ChevronLeftIcon size={16} />
          </button>
          <span className="breadcrumb-folder">
            <InboxIcon size={14} />
            <span>{FOLDER_LABELS[activeFolder]}</span>
          </span>
          <ChevronRightIcon size={13} />
          <span className="breadcrumb-sender">{formatSenderName(summary.sender)}</span>
          <ChevronRightIcon size={13} />
          <span className="breadcrumb-leaf">Message</span>
        </div>

        <div className="pane-header-actions" ref={moreRef}>
          <button
            type="button"
            className="toolbar-icon-btn"
            aria-label="Previous message"
            title="Previous (k)"
            disabled={!hasPrev}
            onClick={onPrevMessage}
          >
            <ChevronUpIcon size={15} />
          </button>
          <button
            type="button"
            className="toolbar-icon-btn"
            aria-label="Next message"
            title="Next (j)"
            disabled={!hasNext}
            onClick={onNextMessage}
          >
            <ChevronDownIcon size={15} />
          </button>
          <button
            type="button"
            className={`toolbar-icon-btn ${summary.is_starred ? 'starred' : ''}`}
            aria-label={summary.is_starred ? 'Unstar message' : 'Star message'}
            title="Star (s)"
            onClick={() => onToggleStar(summary)}
          >
            <StarIcon size={15} filled={summary.is_starred} />
          </button>
          <button
            type="button"
            className="toolbar-icon-btn"
            aria-label="Archive message"
            title="Archive (e)"
            onClick={() => onArchive(summary)}
          >
            <ArchiveIcon size={15} />
          </button>
          <button
            type="button"
            className="toolbar-icon-btn"
            aria-label="Move to Trash"
            title="Delete (#)"
            onClick={() => onTrash(summary)}
          >
            <TrashIcon size={15} />
          </button>

          <div className="popover-anchor">
            <button
              type="button"
              className={`toolbar-icon-btn ${moreOpen ? 'active' : ''}`}
              aria-label="More actions"
              aria-expanded={moreOpen}
              onClick={(e) => {
                e.stopPropagation();
                setMoreOpen((v) => !v);
              }}
            >
              <MoreHorizontalIcon size={15} />
            </button>

            {moreOpen && (
              <div
                className="popover more-popover"
                role="menu"
                onClick={(e) => e.stopPropagation()}
              >
                <button
                  type="button"
                  className="popover-option"
                  role="menuitem"
                  onClick={() => {
                    onToggleRead(summary);
                    setMoreOpen(false);
                  }}
                >
                  <span>{summary.is_read ? 'Mark as unread' : 'Mark as read'}</span>
                </button>
                {activeFolder !== 'inbox' && (
                  <button
                    type="button"
                    className="popover-option"
                    role="menuitem"
                    onClick={() => {
                      onMoveToInbox(summary);
                      setMoreOpen(false);
                    }}
                  >
                    <span>Move to Inbox</span>
                  </button>
                )}
              </div>
            )}
          </div>

          <button
            type="button"
            className="toolbar-icon-btn desktop-only-btn"
            aria-label={readingPaneOpen ? 'Collapse reading pane' : 'Expand reading pane'}
            title="Toggle reading pane (\\)"
            onClick={onToggleReadingPane}
          >
            <PaneRightIcon size={15} />
          </button>
        </div>
      </div>

      <div className="reader-scroll">
        <article className="reader-article">
          <h1 className="reader-subject">{formatDisplaySubject(summary.subject)}</h1>

          <div className="reader-meta-row">
            <div
              className="avatar"
              style={{ backgroundColor: avatarPalette.bg, color: avatarPalette.fg }}
              aria-hidden="true"
            >
              {getInitials(summary.sender)}
            </div>

            <div className="reader-meta-details">
              <div className="reader-sender-inline">
                <span className="reader-sender-name">
                  {formatSenderName(summary.sender)}
                </span>
                <span className="reader-dot" aria-hidden="true">·</span>
                <span className="reader-date">
                  {formatFullTimestamp(summary.internal_date_ms)}
                </span>

                <div className="reader-labels-wrap">
                  {msgLabels.map((lbl) => {
                    const pal = getLabelPalette(lbl);
                    return (
                      <span
                        key={lbl}
                        className="label-chip"
                        style={{ backgroundColor: pal.bg, color: pal.fg }}
                      >
                        {lbl}
                      </span>
                    );
                  })}

                  <div
                    className="popover-anchor"
                    onClick={(e) => e.stopPropagation()}
                  >
                    <button
                      type="button"
                      className="add-label-dashed"
                      onClick={() => setLabelEditorOpen((v) => !v)}
                    >
                      <TagIcon size={11} />
                      <span>Add label</span>
                    </button>

                    {labelEditorOpen && (
                      <LabelEditorPopover
                        availableLabels={availableLabels}
                        selectedLabels={msgLabels}
                        onToggleLabel={(lbl) => onToggleMessageLabel(summary.id, lbl)}
                        onCreateLabel={(name) => onCreateLabel(name, summary.id)}
                        onDeleteLabel={onDeleteLabel}
                        onClose={() => setLabelEditorOpen(false)}
                      />
                    )}
                  </div>
                </div>
              </div>

              {(toRecipients.length > 0 || ccRecipients.length > 0 || hasSanitizedHtml) && (
                <div className="reader-submeta">
                  {toRecipients.length > 0 && (
                    <span className="reader-recipients">
                      To: {toRecipients.map((r) => r.address.name || r.address.email).join(', ')}
                    </span>
                  )}
                  {ccRecipients.length > 0 && (
                    <span className="reader-recipients">
                      Cc: {ccRecipients.map((r) => r.address.name || r.address.email).join(', ')}
                    </span>
                  )}
                  {hasSanitizedHtml && (
                    <div className="view-toggle" role="group" aria-label="Body format">
                      <button
                        type="button"
                        className={viewMode === 'text' ? 'active' : ''}
                        onClick={() => setViewMode('text')}
                      >
                        Text
                      </button>
                      <button
                        type="button"
                        className={viewMode === 'html' ? 'active' : ''}
                        onClick={() => setViewMode('html')}
                      >
                        HTML
                      </button>
                    </div>
                  )}
                </div>
              )}
            </div>
          </div>

          {summary.attachments.length > 0 && (
            <div className="attachments-bar" aria-label="Attachments">
              {summary.attachments.map((att) => (
                <span className="attachment-chip" key={att.id}>
                  <PaperclipIcon size={12} />
                  <span>{att.filename}</span>
                  <span style={{ color: 'var(--text-muted)' }}>
                    ({formatBytes(att.size_bytes)})
                  </span>
                </span>
              ))}
            </div>
          )}

          {bodyError && (
            <div className="callout error" role="alert" style={{ marginBottom: 16 }}>
              {bodyError}
            </div>
          )}

          <div className="reader-body-wrap">
            {isLoadingBody && !body ? (
              <div aria-busy="true" aria-label="Loading message body">
                <div className="skeleton-line" style={{ width: '92%', marginBottom: 10 }} />
                <div className="skeleton-line" style={{ width: '85%', marginBottom: 10 }} />
                <div className="skeleton-line" style={{ width: '78%', marginBottom: 10 }} />
                <div className="skeleton-line" style={{ width: '60%' }} />
                <p style={{ color: 'var(--text-muted)', fontSize: 12, marginTop: 12 }}>
                  Loading full message body…
                </p>
              </div>
            ) : body ? (
              viewMode === 'html' && body.sanitized_html_body ? (
                <div className="html-frame-wrap">
                  <div className="html-security-note">
                    Sandboxed sanitized HTML — scripts, forms, and remote images are blocked.
                  </div>
                  <iframe
                    title="Sandboxed email body"
                    className="html-frame"
                    sandbox=""
                    srcDoc={buildSandboxedHtmlDoc(body.sanitized_html_body)}
                  />
                </div>
              ) : (
                <div className="body-text">
                  {body.text_body
                    ? renderPlainTextWithLinks(body.text_body)
                    : <p className="body-paragraph">{summary.snippet || '(No readable text content)'}</p>}
                </div>
              )
            ) : (
              <div>
                <p className="body-paragraph" style={{ color: 'var(--text-secondary)' }}>
                  {summary.snippet || '(No preview available)'}
                </p>
                <div className="callout warning" style={{ marginTop: 16 }}>
                  {isOffline
                    ? 'Full message body has not been downloaded yet and you appear to be offline.'
                    : 'Full message body is not yet cached locally.'}
                </div>
              </div>
            )}
          </div>

          <div className="reader-actions-footer">
            <button
              type="button"
              className="btn-action"
              onClick={() => handleReplyOrForward('reply')}
            >
              <ReplyIcon size={14} />
              <span>Reply</span>
            </button>
            <button
              type="button"
              className="btn-action"
              onClick={() => handleReplyOrForward('forward')}
            >
              <ForwardIcon size={14} />
              <span>Forward</span>
            </button>
          </div>
        </article>
      </div>
    </main>
  );
};
