import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ConnectView } from './components/ConnectView';
import { HelpDialog } from './components/HelpDialog';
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

const DEFAULT_LABELS = ['Work', 'Personal', 'Follow up', 'Updates'];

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
  const [readingPaneOpen, setReadingPaneOpen] = useState(true);
  const [mobileSidebarOpen, setMobileSidebarOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [storedLabels, setStoredLabels] = useState<string[]>(DEFAULT_LABELS);
  const [listWidth, setListWidth] = useState<number | null>(() => {
    try {
      const saved = window.localStorage.getItem('rustymail.listWidth');
      if (saved) {
        const parsed = Number(saved);
        if (Number.isFinite(parsed) && parsed >= 240 && parsed <= 600) {
          return parsed;
        }
      }
    } catch {
      // ignore
    }
    return null;
  });

  const startResizingList = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      e.preventDefault();
      const startX = e.clientX;
      const listEl = e.currentTarget.previousElementSibling as HTMLElement | null;
      const initialWidth = listWidth ?? listEl?.getBoundingClientRect().width ?? 320;
      document.body.classList.add('resizing-panes');

      const onMouseMove = (moveEvent: MouseEvent) => {
        const delta = moveEvent.clientX - startX;
        const clamped = Math.max(240, Math.min(600, Math.round(initialWidth + delta)));
        setListWidth(clamped);
        try {
          window.localStorage.setItem('rustymail.listWidth', String(clamped));
        } catch {
          // ignore
        }
      };

      const onMouseUp = () => {
        document.body.classList.remove('resizing-panes');
        window.removeEventListener('mousemove', onMouseMove);
        window.removeEventListener('mouseup', onMouseUp);
      };

      window.addEventListener('mousemove', onMouseMove);
      window.addEventListener('mouseup', onMouseUp);
    },
    [listWidth],
  );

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

  const loadLabels = useCallback(
    async (accId: string) => {
      if (!client.listLabels) return;
      try {
        const list = await client.listLabels(accId);
        if (list.length > 0) {
          setStoredLabels((prev) => {
            const merged = [...prev];
            for (const item of list) {
              if (!merged.some((x) => x.toLowerCase() === item.name.toLowerCase())) {
                merged.push(item.name);
              }
            }
            return merged;
          });
        }
      } catch {
        // non-fatal
      }
    },
    [client],
  );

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
            loadLabels(primary.id),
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
  }, [client, loadFolder, loadLabels, loadSyncStatus]);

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

  const handleToggleStar = useCallback(
    async (summary: MessageSummary) => {
      if (!account) return;
      const nextStar = !summary.is_starred;
      setMessages((prev) =>
        prev.map((m) => (m.id === summary.id ? { ...m, is_starred: nextStar } : m)),
      );
      setSelectedSummary((prev) =>
        prev && prev.id === summary.id ? { ...prev, is_starred: nextStar } : prev,
      );
      setSelectedMessage((prev) =>
        prev && prev.summary.id === summary.id
          ? { ...prev, summary: { ...prev.summary, is_starred: nextStar } }
          : prev,
      );
      await client.setMessageStarred?.(account.id, summary.id, nextStar).catch(() => {});
    },
    [account, client],
  );

  const handleToggleRead = useCallback(
    async (summary: MessageSummary) => {
      if (!account) return;
      const nextRead = !summary.is_read;
      setMessages((prev) =>
        prev.map((m) => (m.id === summary.id ? { ...m, is_read: nextRead } : m)),
      );
      setSelectedSummary((prev) =>
        prev && prev.id === summary.id ? { ...prev, is_read: nextRead } : prev,
      );
      setSelectedMessage((prev) =>
        prev && prev.summary.id === summary.id
          ? { ...prev, summary: { ...prev.summary, is_read: nextRead } }
          : prev,
      );
      await client.setMessageRead?.(account.id, summary.id, nextRead).catch(() => {});
    },
    [account, client],
  );

  const handleMoveFolder = useCallback(
    async (summary: MessageSummary, target: MailboxFolder) => {
      if (!account) return;
      setMessages((prev) => prev.filter((m) => m.id !== summary.id));
      if (selectedSummary?.id === summary.id) {
        setSelectedSummary(null);
        setSelectedMessage(null);
      }
      await client.moveMessageFolder?.(account.id, summary.id, target).catch(() => {});
    },
    [account, client, selectedSummary?.id],
  );

  const handleToggleMessageLabel = useCallback(
    async (messageId: string, label: string) => {
      if (!account) return;
      const targetMsg =
        messages.find((m) => m.id === messageId) ??
        (selectedSummary?.id === messageId ? selectedSummary : null);
      if (!targetMsg) return;

      const current = targetMsg.custom_labels ?? [];
      const exists = current.some((l) => l.toLowerCase() === label.toLowerCase());
      const nextLabels = exists
        ? current.filter((l) => l.toLowerCase() !== label.toLowerCase())
        : [...current, label];

      setMessages((prev) =>
        prev.map((m) => (m.id === messageId ? { ...m, custom_labels: nextLabels } : m)),
      );
      setSelectedSummary((prev) =>
        prev && prev.id === messageId ? { ...prev, custom_labels: nextLabels } : prev,
      );
      setSelectedMessage((prev) =>
        prev && prev.summary.id === messageId
          ? { ...prev, summary: { ...prev.summary, custom_labels: nextLabels } }
          : prev,
      );

      await client.setMessageLabels?.(account.id, messageId, nextLabels).catch(() => {});
    },
    [account, client, messages, selectedSummary],
  );

  const handleCreateLabel = useCallback(
    async (name: string, targetMessageId?: string) => {
      if (!account) return;
      const trimmed = name.trim();
      if (!trimmed) return;
      setStoredLabels((prev) =>
        prev.some((l) => l.toLowerCase() === trimmed.toLowerCase())
          ? prev
          : [...prev, trimmed],
      );
      await client.createLabel?.(account.id, trimmed).catch(() => {});
      if (targetMessageId) {
        await handleToggleMessageLabel(targetMessageId, trimmed);
      }
    },
    [account, client, handleToggleMessageLabel],
  );

  const handleDeleteLabel = useCallback(
    async (name: string) => {
      if (!account) return;
      const lower = name.trim().toLowerCase();
      setStoredLabels((prev) => prev.filter((l) => l.toLowerCase() !== lower));
      const strip = (list?: string[]) =>
        (list ?? []).filter((l) => l.toLowerCase() !== lower);
      setMessages((prev) =>
        prev.map((m) => ({ ...m, custom_labels: strip(m.custom_labels) })),
      );
      setSelectedSummary((prev) =>
        prev ? { ...prev, custom_labels: strip(prev.custom_labels) } : prev,
      );
      setSelectedMessage((prev) =>
        prev
          ? {
              ...prev,
              summary: {
                ...prev.summary,
                custom_labels: strip(prev.summary.custom_labels),
              },
            }
          : prev,
      );
      await client.deleteLabel?.(account.id, name).catch(() => {});
    },
    [account, client],
  );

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
        if (helpOpen) {
          setHelpOpen(false);
          return;
        }
        if (searchQueryRef.current) {
          setSearchQuery('');
        }
        if (isTyping) {
          target?.blur();
        }
        return;
      }

      if (isTyping) return;

      if (e.key === '?') {
        e.preventDefault();
        setHelpOpen((v) => !v);
      } else if (e.key === '\\') {
        e.preventDefault();
        setReadingPaneOpen((v) => !v);
      } else if (e.key === 'j' || e.key === 'ArrowDown') {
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
      } else if (e.key === 'u' && selectedSummary) {
        e.preventDefault();
        void handleToggleRead(selectedSummary);
      } else if (e.key === 's' && selectedSummary) {
        e.preventDefault();
        void handleToggleStar(selectedSummary);
      } else if (e.key === 'e' && selectedSummary) {
        e.preventDefault();
        void handleMoveFolder(selectedSummary, 'archive');
      } else if (e.key === '#' && selectedSummary) {
        e.preventDefault();
        void handleMoveFolder(selectedSummary, 'trash');
      } else if (e.key === 'r') {
        e.preventDefault();
        void client.triggerSync(account.id).then(setSyncOverview).catch(() => {});
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [
    account,
    client,
    handleMoveFolder,
    handleToggleRead,
    handleToggleStar,
    helpOpen,
    messages,
    openMessage,
    selectedSummary,
  ]);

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
        loadLabels(connected.id),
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

  const availableLabels = useMemo(() => {
    const merged = [...storedLabels];
    for (const msg of messages) {
      for (const lbl of msg.custom_labels ?? []) {
        if (!merged.some((x) => x.toLowerCase() === lbl.toLowerCase())) {
          merged.push(lbl);
        }
      }
    }
    return merged;
  }, [messages, storedLabels]);

  const inboxUnreadCount = useMemo(() => {
    if (activeFolder !== 'inbox') return 0;
    return messages.filter((m) => !m.is_read).length;
  }, [activeFolder, messages]);

  const selectedIndex = messages.findIndex((m) => m.id === selectedSummary?.id);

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
    <div
      className={`app-shell ${readingPaneOpen ? 'split-open' : 'reader-collapsed'} ${
        selectedSummary ? 'has-selection' : ''
      }`}
    >
      {mobileSidebarOpen && (
        <div
          className="mobile-drawer-backdrop"
          onClick={() => setMobileSidebarOpen(false)}
          aria-hidden="true"
        />
      )}

      <Sidebar
        activeFolder={activeFolder}
        onSelectFolder={handleSelectFolder}
        inboxUnreadCount={inboxUnreadCount}
        account={account}
        syncOverview={syncOverview}
        theme={theme}
        onToggleTheme={() => setTheme((t) => (t === 'dark' ? 'light' : 'dark'))}
        onPauseSync={handlePauseSync}
        onResumeSync={handleResumeSync}
        onDisconnect={handleDisconnect}
        mobileOpen={mobileSidebarOpen}
        onCloseMobile={() => setMobileSidebarOpen(false)}
      />

      <div className="workspace-frame">
        <MessageList
          activeFolder={activeFolder}
          messages={messages}
          selectedMessageId={selectedSummary?.id ?? null}
          onSelectMessage={(summary) => void openMessage(account.id, summary)}
          isLoading={listLoading}
          isLoadingMore={loadingMore}
          hasMore={hasMore}
          onLoadMore={handleLoadMore}
          searchInputRef={searchInputRef}
          searchQuery={searchQuery}
          onSearchChange={setSearchQuery}
          onClearSearch={() => setSearchQuery('')}
          searchResult={searchResult}
          error={listError}
          isOffline={Boolean(syncOverview?.is_offline)}
          isSyncing={Boolean(syncOverview?.is_running)}
          onRefresh={handleRefresh}
          readingPaneOpen={readingPaneOpen}
          onToggleReadingPane={() => setReadingPaneOpen((v) => !v)}
          onOpenMobileSidebar={() => setMobileSidebarOpen(true)}
          availableLabels={availableLabels}
          onToggleMessageLabel={(id, lbl) => void handleToggleMessageLabel(id, lbl)}
          onCreateLabel={(name, targetId) => void handleCreateLabel(name, targetId)}
          onDeleteLabel={(lbl) => void handleDeleteLabel(lbl)}
          listWidth={listWidth}
        />

        {readingPaneOpen && (
          <>
            <div
              className="pane-resizer"
              role="separator"
              aria-orientation="vertical"
              aria-label="Resize message list"
              onMouseDown={startResizingList}
            />
            <ReadingPane
              activeFolder={activeFolder}
              selectedSummary={selectedSummary}
              message={selectedMessage}
              isLoadingBody={loadingBody}
              bodyError={bodyError}
              isOffline={Boolean(syncOverview?.is_offline)}
              readingPaneOpen={readingPaneOpen}
              onToggleReadingPane={() => setReadingPaneOpen((v) => !v)}
              onBackToList={() => {
                setSelectedSummary(null);
                setSelectedMessage(null);
              }}
              hasPrev={selectedIndex > 0}
              hasNext={selectedIndex >= 0 && selectedIndex < messages.length - 1}
              onPrevMessage={() => {
                if (selectedIndex > 0) {
                  void openMessage(account.id, messages[selectedIndex - 1]);
                }
              }}
              onNextMessage={() => {
                if (selectedIndex >= 0 && selectedIndex < messages.length - 1) {
                  void openMessage(account.id, messages[selectedIndex + 1]);
                }
              }}
              onToggleStar={(s) => void handleToggleStar(s)}
              onToggleRead={(s) => void handleToggleRead(s)}
              onArchive={(s) => void handleMoveFolder(s, 'archive')}
              onTrash={(s) => void handleMoveFolder(s, 'trash')}
              onMoveToInbox={(s) => void handleMoveFolder(s, 'inbox')}
              availableLabels={availableLabels}
              onToggleMessageLabel={(id, lbl) => void handleToggleMessageLabel(id, lbl)}
              onCreateLabel={(name, targetId) => void handleCreateLabel(name, targetId)}
              onDeleteLabel={(lbl) => void handleDeleteLabel(lbl)}
              onOpenExternalUrl={handleOpenExternalUrl}
            />
          </>
        )}
      </div>

      <button
        type="button"
        className="help-fab"
        aria-label="Keyboard shortcuts"
        title="Keyboard shortcuts (?)"
        onClick={() => setHelpOpen(true)}
      >
        ?
      </button>

      <HelpDialog open={helpOpen} onClose={() => setHelpOpen(false)} />
    </div>
  );
};
