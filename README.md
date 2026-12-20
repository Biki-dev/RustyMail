# RustyMail

Fast, local-first desktop Gmail reader built with Rust, Tauri 2, React, TypeScript, and SQLite FTS5.

The core Rust crates (`mail-domain`, `mail-application`, `mail-storage`, `mail-google`) are independent of Tauri and React so a future Ratatui terminal UI can reuse the same engine.

## Implemented features

- Google Desktop OAuth 2.0 + PKCE (`S256`) loopback sign-in with `gmail.readonly` scope.
- Refresh token persistence via the OS keyring (`keyring`); access tokens stay in memory only.
- Gmail REST API client (`reqwest`) for profile lookup, paginated message listing, metadata fetches, and lazy full message hydration.
- Resumable background sync worker with bounded concurrency (4), checkpoint persistence, deduplication, and exponential backoff for 429/5xx responses.
- SQLite persistence in the OS app-data directory with WAL mode, versioned migrations, keyset cursor pagination, and account isolation.
- Local SQLite FTS5 full-text search across indexed subjects, senders, snippets, and downloaded plain-text bodies.
- Safe email rendering: plain-text default with controlled external links, plus optional sandboxed sanitized HTML (`ammonia`) with scripts, forms, and remote images blocked.
- Minimal three-pane desktop UI with dark/light theme toggle, keyboard navigation (`j`/`k`/`↑`/`↓`/`/`/`r`/`Esc`), loading skeletons, offline indicator, and sync pause/resume.

## Dependencies

- Rust (1.80+) and Cargo
- Node.js (20+) and npm
- Linux system packages for Tauri 2 (Fedora):
  ```bash
  sudo dnf install webkit2gtk4.1-devel gtk3-devel libsoup3-devel openssl-devel librsvg2-devel libappindicator-gtk3-devel dbus-devel
  ```

## Google Gmail API / OAuth setup

1. Open [Google Cloud Console](https://console.cloud.google.com/) and create or select a project.
2. Enable the **Gmail API**.
3. Configure the **OAuth consent screen** (External/Testing is fine for personal use; add your Gmail address as a test user).
4. Create credentials → **OAuth client ID** → **Desktop app**.
5. Copy `.env.example` to `.env` in the repository root and set:
   ```env
   RUSTYMAIL_GOOGLE_CLIENT_ID=your-desktop-client-id.apps.googleusercontent.com
   RUSTYMAIL_GOOGLE_CLIENT_SECRET=your-optional-client-secret
   ```
6. Launch RustyMail and click **Connect Gmail**.

Never commit `.env`, OAuth tokens, or local SQLite databases.

## Run in development

```bash
cd apps/desktop
npm install
npx tauri dev
```

## Run tests & checks

```bash
# Rust workspace tests, formatting, and lints
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets

# Optional 100k-message SQLite + FTS5 benchmark
cargo test -p mail-storage --test perf_benchmark -- --ignored --nocapture

# Frontend typecheck, unit tests, and production build
cd apps/desktop
npm run typecheck
npm test
npm run build
```

## Known MVP limitations

- Read-only MVP (`gmail.readonly`): composing, sending, replying, archiving, deleting, and marking read/starred on Gmail are not yet implemented.
- Attachment metadata is displayed, but downloading attachment payloads is not yet implemented.
- Live end-to-end verification against a real Gmail account requires your local Google Desktop OAuth credentials in `.env`.
- Ratatui terminal frontend is not yet implemented (core crates are decoupled and ready).
