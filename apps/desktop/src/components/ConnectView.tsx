import React from 'react';
import { MailLogo } from './Icons';

interface ConnectViewProps {
  providerConfigured: boolean;
  isConnecting: boolean;
  error: string | null;
  onConnect: () => void;
}

export const ConnectView: React.FC<ConnectViewProps> = ({
  providerConfigured,
  isConnecting,
  error,
  onConnect,
}) => {
  return (
    <main className="connect-shell">
      <section className="connect-card" aria-label="Connect Gmail account">
        <div className="connect-brand">
          <MailLogo size={24} />
          <span>RustyMail</span>
        </div>

        <p>
          A fast, local-first desktop email reader for Gmail. Your messages are stored
          locally in SQLite with instant full-text search.
        </p>

        {!providerConfigured && (
          <div className="callout warning" role="status">
            <strong>Google OAuth client not configured.</strong>
            <br />
            Copy <code>.env.example</code> to <code>.env</code> and set{' '}
            <code>RUSTYMAIL_GOOGLE_CLIENT_ID</code> using a Google Cloud Desktop OAuth
            client with the Gmail API enabled, then restart RustyMail.
          </div>
        )}

        {error && (
          <div className="callout error" role="alert">
            {error}
          </div>
        )}

        {isConnecting ? (
          <div className="callout warning" role="status">
            Waiting for Google sign-in in your default browser… Complete authorization to
            continue.
          </div>
        ) : null}

        <button
          type="button"
          className="btn-primary"
          onClick={onConnect}
          disabled={!providerConfigured || isConnecting}
        >
          {isConnecting ? 'Authorizing in browser…' : 'Connect Gmail'}
        </button>

        <div className="connect-meta">
          <span>• Read-only Gmail scope (gmail.readonly)</span>
          <span>• Desktop OAuth 2.0 + PKCE loopback flow</span>
          <span>• Refresh tokens stored in your OS keyring</span>
        </div>
      </section>
    </main>
  );
};
