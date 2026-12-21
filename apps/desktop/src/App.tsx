import React, { useCallback, useEffect, useRef, useState } from 'react';
import { ConnectView } from './components/ConnectView';
import { Header } from './components/Header';
import { MessageList } from './components/MessageList';
import { ReadingPane } from './components/ReadingPane';
import { Sidebar } from './components/Sidebar';
import { type MailClient, tauriMailClient } from './services/tauri';
import type {
  Account,
  MailboxFolder,
  Message,
  MessageSummary,
  PageCursor,
  SearchResult,
  SyncOverview,
} from './types/mail';

interface AppProps {
  client?: MailClient;
}

export const App: React.FC<AppProps> = ({ client = tauriMailClient }) => {
  const [bootstrapping, setBootstrapping] = useState(true);
  const [providerConfigured, setProviderConfigured] = useState(false);
  const [account, setAccount] = useState<Account | null>(null);
  const [isConnecting, setIsConnecting] = useState(false);
  const [connectError, setConnectError] = useState<string | null>(null);

  const [theme, setTheme] = useState<'dark' | 'light'>(() => {
    try {
      return window.localStorage.getItem('rustymail.theme') === 'light' ? 'light' : 'dark';
    } catch {
      return 'dark';
    }
  });

  const [activeFolder, setActiveFolder] = useState<MailboxFolder>('inbox');
  const [messages, setMessages] = useState<MessageSummary[]>([]);
  const [nextCursor, setNextCursor] = useState<PageCursor | null>(null);
  const [hasMore, setHasMore] = useState(false);
  const [listLoading, setListLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [listError, setListError] = useState<string | null>(null);

  const [searchQuery, setSearchQuery] = useState('');
  const [searchResult, setSearchResult] = useState<SearchResult | null>(null);

  const [selectedSummary, setSelectedSummary] = useState<MessageSummary | null>(null);
  const [selectedMessage, setSelectedMessage] = useState<Message | null>(null);
  const [loadingBody, setLoadingBody] = useState(false);
  const [bodyError, setBodyError] = useState<string | null>(null);

  const [syncOverview, setSyncOverview] = useState<SyncOverview | null>(null);

  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const activeMessageRequestRef = useRef<string | null>(null);
  const activeFolderRef = useRef<MailboxFolder>('inbox');
  const searchQueryRef = useRef<string>('');

  activeFolderRef.current = activeFolder;
  searchQueryRef.current = searchQuery;

  useEffect(() => {
    document.documentElement.setAttribute('data-theme', theme);
    try {
      window.localStorage.setItem('rustymail.theme', theme);
    } catch {
      // ignore storage errors
    }
  }, [theme]);

  const loadFolder = useCallback(
    async (
      accId: string,
      folder: MailboxFolder,
      cursor: PageCursor | null = null,
      append = false,
    ) => {
      if (append) {
        setLoadingMore(true);
      } else {
        setListLoading(true);
      }
      setListError(null);

      try {
        const page = await client.listMessages(accId, folder, 50, cursor);
        setMessages((prev) => (append ? [...prev, ...page.items] : page.items));
        setNextCursor(page.next_cursor);
        setHasMore(page.has_more);
      } catch (err) {
        setListError(err instanceof Error ? err.message : String(err));
      } finally {
        setListLoading(false);
        setLoadingMore(false);
      }
    },
    [client],
  );

  const loadSyncStatus = useCallback(
    async (accId: string) => {
      try {
        const overview = await client.getSyncStatus(accId);
        setSyncOverview(overview);
      } catch {
        // non-fatal
      }
    },
    [client],
  );

  const openMessage = useCallback(
    async (accId: string, summary: MessageSummary) => {
      const readSummary = summary.is_read ? summary : { ...summary, is_read: true };
      setSelectedSummary(readSummary);
      if (!summary.is_read) {
        setMessages((prev) =>
          prev.map((m) => (m.id === summary.id ? { ...m, is_read: true } : m)),
        );
      }
      setBodyError(null);
      activeMessageRequestRef.current = summary.id;

      // Read local cache immediately first.
      setLoadingBody(summary.body_state !== 'available');
      try {
        const local = await client.getMessage(accId, summary.id, false);
        if (activeMessageRequestRef.current !== summary.id) return;
        setSelectedMessage(local);

        if (local.body) {
          setLoadingBody(false);
          return;
        }

        // Lazy remote hydration if body missing locally.
        const hydrated = await client.getMessage(accId, summary.id, true);
        if (activeMessageRequestRef.current !== summary.id) return;
        setSelectedMessage(hydrated);
      } catch (err) {
        if (activeMessageRequestRef.current !== summary.id) return;
        setBodyError(err instanceof Error ? err.message : String(err));
      } finally {
        if (activeMessageRequestRef.current === summary.id) {
          setLoadingBody(false);
        }
      }
    },
    [client],
  );

  // Initial bootstrap (loads existing DB accounts immediately).
  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const boot = await client.getBootstrap();
        if (cancelled) return;
        setProviderConfigured(boot.provider_configured);
        if (boot.accounts.length > 0) {
          const primary = boot.accounts[0];
          setAccount(primary);
          await Promise.all([
            loadFolder(primary.id, 'inbox'),
            loadSyncStatus(primary.id),
          ]);
        }
      } catch (err) {
        if (!cancelled) {
          setConnectError(err instanceof Error ? err.message : String(err));
        }
      } finally {
        if (!cancelled) {
          setBootstrapping(false);
        }
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [client, loadFolder, loadSyncStatus]);

  // Subscribe to backend sync events.
  useEffect(() => {
    if (!account) return;
    let unlisten: (() => void) | undefined;

    client
      .onSyncEvent((event) => {
        if (event.type === 'progress' && event.overview.account_id === account.id) {
          setSyncOverview(event.overview);
        } else if (
          event.type === 'messages_updated' &&
          event.account_id === account.id &&
          searchQueryRef.current.trim().length === 0
        ) {
          void loadFolder(account.id, activeFolderRef.current);
        } else if (
          event.type === 'body_hydrated' &&
          event.account_id === account.id &&
          activeMessageRequestRef.current === event.message_id
        ) {
          void client
            .getMessage(account.id, event.message_id, false)
            .then((m) => {
              if (activeMessageRequestRef.current === event.message_id) {
                setSelectedMessage(m);
              }
            })
            .catch(() => {});
        } else if (event.type === 'error' && event.account_id === account.id) {
          setListError(event.message);
        }
      })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});

    return () => {
      if (unlisten) unlisten();
    };
  }, [account, client, loadFolder]);

  // Debounced local SQLite FTS5 search.
  useEffect(() => {
    if (!account) return;
    const trimmed = searchQuery.trim();
    if (!trimmed) {
      setSearchResult(null);
      void loadFolder(account.id, activeFolder);
      return;
    }

    const timer = window.setTimeout(async () => {
      setListLoading(true);
      setListError(null);
      try {
        const result = await client.searchMessages(account.id, trimmed, 100);
        setSearchResult(result);
        setMessages(result.items);
        setHasMore(false);
        setNextCursor(null);
      } catch (err) {
        setListError(err instanceof Error ? err.message : String(err));
      } finally {
        setListLoading(false);
      }
    }, 180);

    return () => window.clearTimeout(timer);
  }, [account, activeFolder, searchQuery, client, loadFolder]);

  // Keyboard navigation.
  useEffect(() => {
    if (!account) return;
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const isTyping =
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.isContentEditable);

      if (e.key === '/' && !isTyping) {
        e.preventDefault();
        searchInputRef.current?.focus();
        return;
      }

      if (e.key === 'Escape') {
        if (searchQueryRef.current) {
          setSearchQuery('');
        }
        if (isTyping) {
          target?.blur();
        }
        return;
      }

      if (isTyping) return;

      if (e.key === 'j' || e.key === 'ArrowDown') {
        if (messages.length === 0) return;
        e.preventDefault();
        const idx = messages.findIndex((m) => m.id === selectedSummary?.id);
        const next = messages[Math.min(idx + 1, messages.length - 1)];
        if (next) void openMessage(account.id, next);
      } else if (e.key === 'k' || e.key === 'ArrowUp') {
        if (messages.length === 0) return;
        e.preventDefault();
        const idx = messages.findIndex((m) => m.id === selectedSummary?.id);
        const prevIdx = idx <= 0 ? 0 : idx - 1;
        const prev = messages[prevIdx];
        if (prev) void openMessage(account.id, prev);
      } else if (e.key === 'r') {
        e.preventDefault();
        void client.triggerSync(account.id).then(setSyncOverview).catch(() => {});
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [account, client, messages, openMessage, selectedSummary?.id]);

  const handleConnect = async () => {
    setIsConnecting(true);
    setConnectError(null);
    try {
      const connected = await client.connectGmailAccount();
      setAccount(connected);
      setActiveFolder('inbox');
      await Promise.all([
        loadFolder(connected.id, 'inbox'),
        loadSyncStatus(connected.id),
      ]);
    } catch (err) {
      setConnectError(err instanceof Error ? err.message : String(err));
    } finally {
      setIsConnecting(false);
    }
  };

  const handleDisconnect = async () => {
    if (!account) return;
    try {
      await client.disconnectAccount(account.id);
      setAccount(null);
      setMessages([]);
      setSelectedSummary(null);
      setSelectedMessage(null);
      setSyncOverview(null);
      setSearchQuery('');
      setSearchResult(null);
    } catch (err) {
      setListError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleSelectFolder = (folder: MailboxFolder) => {
    setActiveFolder(folder);
    setSearchQuery('');
    setSearchResult(null);
    setSelectedSummary(null);
    setSelectedMessage(null);
  };

  const handleRefresh = async () => {
    if (!account) return;
    setListError(null);
    try {
      const overview = await client.triggerSync(account.id);
      setSyncOverview(overview);
    } catch (err) {
      setListError(err instanceof Error ? err.message : String(err));
    }
  };

  const handlePauseSync = async () => {
    if (!account) return;
    try {
      setSyncOverview(await client.pauseSync(account.id));
    } catch {
      // ignore
    }
  };

  const handleResumeSync = async () => {
    if (!account) return;
    try {
      setSyncOverview(await client.resumeSync(account.id));
    } catch {
      // ignore
    }
  };

  const handleLoadMore = () => {
    if (!account || !nextCursor) return;
    void loadFolder(account.id, activeFolder, nextCursor, true);
  };

  const handleOpenExternalUrl = (url: string) => {
    void client.openExternalUrl(url).catch(() => {});
  };

  if (bootstrapping) {
    return (
      <main className="connect-shell">
        <p style={{ color: 'var(--text-muted)' }}>Starting RustyMail…</p>
      </main>
    );
  }

  if (!account) {
    return (
      <ConnectView
        providerConfigured={providerConfigured}
        isConnecting={isConnecting}
        error={connectError}
        onConnect={handleConnect}
      />
    );
  }

  return (
    <div className="app-shell">
      <Sidebar
        activeFolder={activeFolder}
        onSelectFolder={handleSelectFolder}
        account={account}
        syncOverview={syncOverview}
        theme={theme}
        onToggleTheme={() => setTheme((t) => (t === 'dark' ? 'light' : 'dark'))}
        onPauseSync={handlePauseSync}
        onResumeSync={handleResumeSync}
        onDisconnect={handleDisconnect}
      />

      <Header
        searchInputRef={searchInputRef}
        searchQuery={searchQuery}
        onSearchChange={setSearchQuery}
        onClearSearch={() => setSearchQuery('')}
        account={account}
        syncOverview={syncOverview}
        onRefresh={handleRefresh}
      />

      <MessageList
        activeFolder={activeFolder}
        messages={messages}
        selectedMessageId={selectedSummary?.id ?? null}
        onSelectMessage={(summary) => void openMessage(account.id, summary)}
        isLoading={listLoading}
        isLoadingMore={loadingMore}
        hasMore={hasMore}
        onLoadMore={handleLoadMore}
        searchQuery={searchQuery}
        searchResult={searchResult}
        error={listError}
        isOffline={Boolean(syncOverview?.is_offline)}
      />

      <ReadingPane
        selectedSummary={selectedSummary}
        message={selectedMessage}
        isLoadingBody={loadingBody}
        bodyError={bodyError}
        isOffline={Boolean(syncOverview?.is_offline)}
        onOpenExternalUrl={handleOpenExternalUrl}
      />
    </div>
  );
};

export default App;
