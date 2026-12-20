import React, { useEffect, useState } from 'react';
import type { Message, MessageSummary } from '../types/mail';
import {
  formatBytes,
  formatDisplaySubject,
  formatFullTimestamp,
  formatSenderName,
  getInitials,
} from '../utils/format';
import { MailLogo, PaperclipIcon } from './Icons';

interface ReadingPaneProps {
  selectedSummary: MessageSummary | null;
  message: Message | null;
  isLoadingBody: boolean;
  bodyError: string | null;
  isOffline: boolean;
  onOpenExternalUrl: (url: string) => void;
}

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
    font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, sans-serif;
    font-size: 13.5px;
    line-height: 1.55;
    color: #1f2937;
    background: #ffffff;
    word-break: break-word;
  }
  a { color: #c2410c; }
  pre, code { white-space: pre-wrap; font-family: ui-monospace, monospace; font-size: 12px; }
  blockquote { margin: 8px 0; padding-left: 12px; border-left: 3px solid #e5e7eb; color: #4b5563; }
</style>
</head>
<body>${sanitizedHtml}</body>
</html>`;
}

export const ReadingPane: React.FC<ReadingPaneProps> = ({
  selectedSummary,
  message,
  isLoadingBody,
  bodyError,
  isOffline,
  onOpenExternalUrl,
}) => {
  const [viewMode, setViewMode] = useState<'text' | 'html'>('text');

  useEffect(() => {
    setViewMode('text');
  }, [selectedSummary?.id]);

  if (!selectedSummary) {
    return (
      <main className="reading-pane" aria-label="Message reader">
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

  const renderPlainTextWithLinks = (text: string) => {
    const parts = text.split(URL_REGEX);
    return parts.map((part, idx) => {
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
    });
  };

  return (
    <main className="reading-pane" aria-label="Message reader">
      <article className="reader-article">
        <h1 className="reader-subject">{formatDisplaySubject(summary.subject)}</h1>

        <div className="reader-meta-card">
          <div className="reader-sender-group">
            <div className="avatar" aria-hidden="true">
              {getInitials(summary.sender)}
            </div>
            <div>
              <div className="reader-sender-line">
                <span className="reader-sender-name">
                  {formatSenderName(summary.sender)}
                </span>
                {summary.sender.email && summary.sender.name && (
                  <span className="reader-sender-email">&lt;{summary.sender.email}&gt;</span>
                )}
              </div>
              {toRecipients.length > 0 && (
                <div className="reader-recipients">
                  To: {toRecipients.map((r) => r.address.name || r.address.email).join(', ')}
                </div>
              )}
              {ccRecipients.length > 0 && (
                <div className="reader-recipients">
                  Cc: {ccRecipients.map((r) => r.address.name || r.address.email).join(', ')}
                </div>
              )}
            </div>
          </div>

          <div className="reader-right-meta">
            <span className="reader-date">
              {formatFullTimestamp(summary.internal_date_ms)}
            </span>
            <div className="badge-row">
              {body ? (
                <span className="mini-badge">Cached offline</span>
              ) : (
                <span className="mini-badge">Metadata only</span>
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
            <p className="body-text">
              {body.text_body
                ? renderPlainTextWithLinks(body.text_body)
                : summary.snippet || '(No readable text content)'}
            </p>
          )
        ) : (
          <div>
            <p className="body-text" style={{ color: 'var(--text-secondary)' }}>
              {summary.snippet || '(No preview available)'}
            </p>
            <div className="callout warning" style={{ marginTop: 18 }}>
              {isOffline
                ? 'Full message body has not been downloaded yet and you appear to be offline.'
                : 'Full message body is not yet cached locally.'}
            </div>
          </div>
        )}
      </article>
    </main>
  );
};
