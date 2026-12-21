import { render, screen, fireEvent, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { App } from './App';
import type { MailClient } from './services/tauri';
import type { Account, MessageSummary, SyncOverview } from './types/mail';

const SAMPLE_ACCOUNT: Account = {
  id: 'acc-1',
  email: 'reader@example.com',
  provider: 'gmail',
  created_at_ms: 1700000000000,
  updated_at_ms: 1700000000000,
};

const SAMPLE_MESSAGES: MessageSummary[] = [
  {
    id: 'msg-1',
    account_id: 'acc-1',
    provider_message_id: 'gm-1',
    provider_thread_id: 'th-1',
    sender: { name: 'Alice Smith', email: 'alice@example.com' },
    recipients: [{ kind: 'to', address: { name: null, email: 'reader@example.com' } }],
    subject: 'Welcome to RustyMail',
    snippet: 'Local-first email synced to SQLite',
    internal_date_ms: 1700000100000,
    label_ids: ['INBOX', 'UNREAD'],
    is_read: false,
    is_starred: true,
    has_attachments: true,
    attachments: [
      { id: 'a1', filename: 'guide.pdf', mime_type: 'application/pdf', size_bytes: 2048 },
    ],
    body_state: 'missing',
  },
  {
    id: 'msg-2',
    account_id: 'acc-1',
    provider_message_id: 'gm-2',
    provider_thread_id: 'th-2',
    sender: { name: 'Bob Jones', email: 'bob@example.com' },
    recipients: [{ kind: 'to', address: { name: null, email: 'reader@example.com' } }],
    subject: 'Rust workspace notes',
    snippet: 'Let us keep mail-domain pure',
    internal_date_ms: 1700000000000,
    label_ids: ['INBOX'],
    is_read: true,
    is_starred: false,
    has_attachments: false,
    attachments: [],
    body_state: 'available',
  },
];

const SAMPLE_SYNC: SyncOverview = {
  account_id: 'acc-1',
  inbox: {
    account_id: 'acc-1',
    scope: 'inbox',
    page_token: null,
    status: 'completed',
    last_successful_sync_ms: 1700000200000,
    last_error: null,
    updated_at_ms: 1700000200000,
  },
  archive: {
    account_id: 'acc-1',
    scope: 'archive',
    page_token: 'next-tok',
    status: 'syncing',
    last_successful_sync_ms: 1700000200000,
    last_error: null,
    updated_at_ms: 1700000200000,
  },
  indexed_messages: 50,
  hydrated_bodies: 12,
  is_paused: false,
  is_offline: false,
  is_running: true,
};

function createMockClient(overrides: Partial<MailClient> = {}): MailClient {
  return {
    getBootstrap: vi.fn().mockResolvedValue({
      accounts: [],
      provider_configured: false,
    }),
    connectGmailAccount: vi.fn().mockResolvedValue(SAMPLE_ACCOUNT),
    disconnectAccount: vi.fn().mockResolvedValue(undefined),
    listMessages: vi.fn().mockResolvedValue({
      items: SAMPLE_MESSAGES,
      next_cursor: null,
      has_more: false,
    }),
    getMessage: vi.fn().mockResolvedValue({
      summary: SAMPLE_MESSAGES[0],
      body: {
        message_id: 'msg-1',
        text_body: 'Hello from the hydrated plain text body.',
        sanitized_html_body: null,
        downloaded_at_ms: 1700000300000,
      },
    }),
    searchMessages: vi.fn().mockResolvedValue({
      query: 'rust',
      items: [SAMPLE_MESSAGES[1]],
      total_indexed_messages: 50,
      total_indexed_bodies: 12,
      archive_sync_complete: false,
      has_more: false,
    }),
    getSyncStatus: vi.fn().mockResolvedValue(SAMPLE_SYNC),
    triggerSync: vi.fn().mockResolvedValue(SAMPLE_SYNC),
    pauseSync: vi.fn().mockResolvedValue({ ...SAMPLE_SYNC, is_paused: true, is_running: false }),
    resumeSync: vi.fn().mockResolvedValue(SAMPLE_SYNC),
    openExternalUrl: vi.fn().mockResolvedValue(undefined),
    onSyncEvent: vi.fn().mockResolvedValue(() => {}),
    ...overrides,
  };
}

describe('RustyMail App', () => {
  it('shows first-launch connect screen with missing config notice', async () => {
    const client = createMockClient();
    render(<App client={client} />);

    expect(await screen.findByText(/Google OAuth client not configured/i)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Connect Gmail/i })).toBeDisabled();
  });

  it('renders connected inbox and sync progress indicator', async () => {
    const client = createMockClient({
      getBootstrap: vi.fn().mockResolvedValue({
        accounts: [SAMPLE_ACCOUNT],
        provider_configured: true,
      }),
    });

    render(<App client={client} />);

    expect(await screen.findByText('Welcome to RustyMail')).toBeInTheDocument();
    expect(screen.getByText('Rust workspace notes')).toBeInTheDocument();
    expect(screen.getByTestId('sync-status-pill')).toHaveTextContent('Syncing…');
    expect(screen.getByTestId('sync-card')).toHaveTextContent('50 messages');
  });

  it('shows body loading state and then renders fetched message body', async () => {
    let resolveRemote!: (val: unknown) => void;
    const client = createMockClient({
      getBootstrap: vi.fn().mockResolvedValue({
        accounts: [SAMPLE_ACCOUNT],
        provider_configured: true,
      }),
      getMessage: vi.fn().mockImplementation((_acc, _id, fetchIfMissing) => {
        if (!fetchIfMissing) {
          return Promise.resolve({ summary: SAMPLE_MESSAGES[0], body: null });
        }
        return new Promise((resolve) => {
          resolveRemote = resolve;
        });
      }),
    });

    render(<App client={client} />);
    const row = await screen.findByText('Welcome to RustyMail');
    fireEvent.click(row);

    expect(await screen.findByText(/Loading full message body/i)).toBeInTheDocument();

    resolveRemote({
      summary: { ...SAMPLE_MESSAGES[0], body_state: 'available' },
      body: {
        message_id: 'msg-1',
        text_body: 'Hydrated body content',
        sanitized_html_body: null,
        downloaded_at_ms: 1700000500000,
      },
    });

    expect(await screen.findByText('Hydrated body content')).toBeInTheDocument();
  });

  it('executes debounced local search and handles empty search results', async () => {
    const searchMock = vi
      .fn()
      .mockResolvedValueOnce({
        query: 'rust',
        items: [SAMPLE_MESSAGES[1]],
        total_indexed_messages: 50,
        total_indexed_bodies: 12,
        archive_sync_complete: false,
        has_more: false,
      })
      .mockResolvedValueOnce({
        query: 'zzzznotfound',
        items: [],
        total_indexed_messages: 50,
        total_indexed_bodies: 12,
        archive_sync_complete: false,
        has_more: false,
      });

    const client = createMockClient({
      getBootstrap: vi.fn().mockResolvedValue({
        accounts: [SAMPLE_ACCOUNT],
        provider_configured: true,
      }),
      searchMessages: searchMock,
    });

    render(<App client={client} />);
    await screen.findByText('Welcome to RustyMail');

    const input = screen.getByLabelText('Search local emails');
    fireEvent.change(input, { target: { value: 'rust' } });

    await waitFor(() => {
      expect(searchMock).toHaveBeenCalledWith('acc-1', 'rust', 100);
    });
    expect(await screen.findByText(/Archive indexing in progress/i)).toBeInTheDocument();
    expect(screen.getByText('Rust workspace notes')).toBeInTheDocument();

    fireEvent.change(input, { target: { value: 'zzzznotfound' } });
    expect(await screen.findByText('No matching messages')).toBeInTheDocument();
  });

  it('shows offline and sync error states clearly', async () => {
    const client = createMockClient({
      getBootstrap: vi.fn().mockResolvedValue({
        accounts: [SAMPLE_ACCOUNT],
        provider_configured: true,
      }),
      getSyncStatus: vi.fn().mockResolvedValue({
        ...SAMPLE_SYNC,
        is_running: false,
        is_offline: true,
        archive: {
          ...SAMPLE_SYNC.archive,
          status: 'error',
          last_error: 'network unreachable',
        },
      }),
      listMessages: vi.fn().mockRejectedValue(new Error('SQLite read failed')),
    });

    render(<App client={client} />);
    expect(await screen.findByText(/Offline — showing locally cached messages/i)).toBeInTheDocument();
    expect(await screen.findByText('SQLite read failed')).toBeInTheDocument();
    expect(screen.getByTestId('sync-status-pill')).toHaveTextContent('Offline');
  });

  it('filters by unread, toggles display previews, and opens keyboard shortcuts dialog', async () => {
    const todayMs = Date.now() - 1000 * 60 * 5;
    const messages: MessageSummary[] = [
      { ...SAMPLE_MESSAGES[0], internal_date_ms: todayMs, is_read: false, custom_labels: ['Work'] },
      { ...SAMPLE_MESSAGES[1], internal_date_ms: todayMs - 1000 * 60 * 60 * 48, is_read: true },
    ];
    const client = createMockClient({
      getBootstrap: vi.fn().mockResolvedValue({
        accounts: [SAMPLE_ACCOUNT],
        provider_configured: true,
      }),
      listMessages: vi.fn().mockResolvedValue({
        items: messages,
        next_cursor: null,
        has_more: false,
      }),
    });

    render(<App client={client} />);
    expect(await screen.findByText('Today')).toBeInTheDocument();
    expect(screen.getByText('Earlier')).toBeInTheDocument();

    // Filter to Unread only
    fireEvent.click(screen.getByRole('button', { name: 'Filter messages' }));
    fireEvent.click(screen.getByRole('radio', { name: 'Unread only' }));
    expect(screen.queryByText('Rust workspace notes')).not.toBeInTheDocument();
    expect(screen.getByText('Welcome to RustyMail')).toBeInTheDocument();

    // Reset filters
    fireEvent.click(screen.getByRole('button', { name: 'Reset' }));
    expect(screen.getByText('Rust workspace notes')).toBeInTheDocument();

    // Display -> Show previews
    fireEvent.click(screen.getByRole('button', { name: 'Display options' }));
    fireEvent.click(screen.getByRole('menuitemcheckbox', { name: 'Show previews' }));
    expect(screen.getByText('Local-first email synced to SQLite')).toBeInTheDocument();

    // Keyboard shortcuts dialog
    fireEvent.click(screen.getByRole('button', { name: 'Keyboard shortcuts' }));
    expect(await screen.findByRole('dialog', { name: 'Keyboard shortcuts' })).toBeInTheDocument();
    expect(screen.getByText('Next message')).toBeInTheDocument();
  });

  it('collapses reading pane to reveal label chips, edits labels, and runs message actions', async () => {
    const setMessageLabels = vi.fn().mockResolvedValue(['Work', 'Urgent']);
    const createLabel = vi.fn().mockResolvedValue({
      id: 'lbl-urgent',
      account_id: 'acc-1',
      name: 'Urgent',
      color: 'rose',
    });
    const deleteLabel = vi.fn().mockResolvedValue(undefined);
    const setMessageStarred = vi.fn().mockResolvedValue(undefined);
    const setMessageRead = vi.fn().mockResolvedValue(undefined);
    const moveMessageFolder = vi.fn().mockResolvedValue(undefined);

    const messages: MessageSummary[] = [
      { ...SAMPLE_MESSAGES[0], custom_labels: ['Work'] },
    ];
    const client = createMockClient({
      getBootstrap: vi.fn().mockResolvedValue({
        accounts: [SAMPLE_ACCOUNT],
        provider_configured: true,
      }),
      listMessages: vi.fn().mockResolvedValue({
        items: messages,
        next_cursor: null,
        has_more: false,
      }),
      getMessage: vi.fn().mockResolvedValue({
        summary: { ...SAMPLE_MESSAGES[0], is_read: true, custom_labels: ['Work'] },
        body: {
          message_id: 'msg-1',
          text_body: 'Body loaded',
          sanitized_html_body: null,
          downloaded_at_ms: 1700000300000,
        },
      }),
      listLabels: vi.fn().mockResolvedValue([]),
      setMessageLabels,
      createLabel,
      deleteLabel,
      setMessageStarred,
      setMessageRead,
      moveMessageFolder,
    });

    render(<App client={client} />);
    await screen.findByText('Welcome to RustyMail');

    // Reading pane open: shows +1 badge in inbox row
    expect(screen.getByText('+1')).toBeInTheDocument();

    // Collapse reading pane: shows individual chip
    fireEvent.click(screen.getAllByRole('button', { name: 'Collapse reading pane' })[0]);
    expect(screen.queryByText('+1')).not.toBeInTheDocument();
    expect(await screen.findByText('Work')).toBeInTheDocument();

    // Open label editor & create a new label
    fireEvent.click(screen.getByText('Work'));
    const labelInput = await screen.findByPlaceholderText('Find or create a label...');
    fireEvent.change(labelInput, { target: { value: 'Urgent' } });
    fireEvent.click(screen.getByText(/Create/i));

    await waitFor(() => {
      expect(createLabel).toHaveBeenCalledWith('acc-1', 'Urgent');
      expect(setMessageLabels).toHaveBeenCalledWith('acc-1', 'msg-1', ['Work', 'Urgent']);
    });

    // Delete 'Urgent' label permanently via its left cross icon
    fireEvent.click(screen.getByRole('button', { name: 'Delete label Urgent' }));
    await waitFor(() => {
      expect(deleteLabel).toHaveBeenCalledWith('acc-1', 'Urgent');
    });
    expect(screen.queryByRole('button', { name: 'Delete label Urgent' })).not.toBeInTheDocument();

    // Verify sidebar search button was permanently removed and resizer separator exists
    expect(screen.queryByRole('button', { name: 'Focus search' })).not.toBeInTheDocument();

    // Re-expand reading pane, open message, and test Unstar / Mark unread / Archive
    fireEvent.click(screen.getByRole('button', { name: 'Expand reading pane' }));
    expect(screen.getByRole('separator', { name: 'Resize message list' })).toBeInTheDocument();
    fireEvent.click(screen.getByText('Welcome to RustyMail'));

    const starBtn = await screen.findByRole('button', { name: 'Unstar message' });
    fireEvent.click(starBtn);
    await waitFor(() => expect(setMessageStarred).toHaveBeenCalledWith('acc-1', 'msg-1', false));

    fireEvent.click(screen.getByRole('button', { name: 'More actions' }));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Mark as unread' }));
    await waitFor(() => expect(setMessageRead).toHaveBeenCalledWith('acc-1', 'msg-1', false));

    fireEvent.click(screen.getByRole('button', { name: 'Archive message' }));
    await waitFor(() => expect(moveMessageFolder).toHaveBeenCalledWith('acc-1', 'msg-1', 'archive'));
  });
});
