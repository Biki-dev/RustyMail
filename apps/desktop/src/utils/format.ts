import type { EmailAddress, MessageSummary } from '../types/mail';

export function formatSenderName(sender: EmailAddress): string {
  if (sender.name && sender.name.trim().length > 0) {
    return sender.name.trim();
  }
  if (sender.email && sender.email.trim().length > 0) {
    return sender.email.trim();
  }
  return 'Unknown sender';
}

export function formatDisplaySubject(subject: string): string {
  const trimmed = subject.trim();
  return trimmed.length > 0 ? trimmed : '(no subject)';
}

export function formatShortTimestamp(ms: number): string {
  if (!ms || ms <= 0) return '';
  const date = new Date(ms);
  const now = new Date();
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startOfYesterday = startOfToday - 24 * 60 * 60 * 1000;

  if (ms >= startOfToday) {
    return date.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
  }

  if (ms >= startOfYesterday) {
    return '1d';
  }

  const sameYear = date.getFullYear() === now.getFullYear();
  if (sameYear) {
    return date.toLocaleDateString([], { month: 'short', day: 'numeric' });
  }

  return date.toLocaleDateString([], {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
  });
}

export function formatFullTimestamp(ms: number): string {
  if (!ms || ms <= 0) return 'Unknown date';
  const date = new Date(ms);
  const now = new Date();
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startOfYesterday = startOfToday - 24 * 60 * 60 * 1000;
  const timePart = date.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });

  if (ms >= startOfToday) {
    return `Today, ${timePart}`;
  }
  if (ms >= startOfYesterday) {
    return `Yesterday, ${timePart}`;
  }

  return date.toLocaleString([], {
    month: 'short',
    day: 'numeric',
    year: date.getFullYear() !== now.getFullYear() ? 'numeric' : undefined,
    hour: 'numeric',
    minute: '2-digit',
  });
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function getInitials(sender: EmailAddress): string {
  const source = formatSenderName(sender);
  const parts = source.split(/[\s.@_-]+/).filter(Boolean);
  if (parts.length >= 2) {
    return (parts[0][0] + parts[1][0]).toUpperCase();
  }
  return source.slice(0, 2).toUpperCase();
}

export interface DateGroup {
  key: 'today' | 'yesterday' | 'earlier';
  label: string;
  items: MessageSummary[];
}

export function groupMessagesByDate(messages: MessageSummary[]): DateGroup[] {
  const now = new Date();
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startOfYesterday = startOfToday - 24 * 60 * 60 * 1000;

  const today: MessageSummary[] = [];
  const yesterday: MessageSummary[] = [];
  const earlier: MessageSummary[] = [];

  for (const msg of messages) {
    if (msg.internal_date_ms >= startOfToday) {
      today.push(msg);
    } else if (msg.internal_date_ms >= startOfYesterday) {
      yesterday.push(msg);
    } else {
      earlier.push(msg);
    }
  }

  const groups: DateGroup[] = [];
  if (today.length > 0) groups.push({ key: 'today', label: 'Today', items: today });
  if (yesterday.length > 0) groups.push({ key: 'yesterday', label: 'Yesterday', items: yesterday });
  if (earlier.length > 0) groups.push({ key: 'earlier', label: 'Earlier', items: earlier });
  return groups;
}

const AVATAR_PALETTES = [
  { bg: '#e5e0fa', fg: '#4338ca' },
  { bg: '#f9e0ea', fg: '#9d174d' },
  { bg: '#e4e9f2', fg: '#334155' },
  { bg: '#ece7df', fg: '#57534e' },
  { bg: '#dbeafe', fg: '#1d4ed8' },
  { bg: '#d6f2e2', fg: '#166534' },
  { bg: '#f7e5cc', fg: '#9a3412' },
];

export function getAvatarPalette(sender: EmailAddress): { bg: string; fg: string } {
  const key = (sender.email || sender.name || 'x').toLowerCase();
  let hash = 0;
  for (let i = 0; i < key.length; i++) {
    hash = (hash * 31 + key.charCodeAt(i)) >>> 0;
  }
  return AVATAR_PALETTES[hash % AVATAR_PALETTES.length];
}

const LABEL_COLORS: Record<string, { bg: string; fg: string }> = {
  violet: { bg: '#e5dff8', fg: '#3b2b7a' },
  green: { bg: '#d7f0df', fg: '#165b33' },
  amber: { bg: '#f5e2c4', fg: '#6b420b' },
  blue: { bg: '#dae8fa', fg: '#1e467c' },
  rose: { bg: '#f5dce4', fg: '#78223d' },
  slate: { bg: '#e5e7eb', fg: '#374151' },
};

const KNOWN_LABEL_COLORS: Record<string, string> = {
  work: 'violet',
  personal: 'green',
  'follow up': 'amber',
  updates: 'blue',
};

export function getLabelPalette(name: string, colorHint?: string): { bg: string; fg: string } {
  const lower = name.trim().toLowerCase();
  if (colorHint && LABEL_COLORS[colorHint]) {
    return LABEL_COLORS[colorHint];
  }
  if (KNOWN_LABEL_COLORS[lower]) {
    return LABEL_COLORS[KNOWN_LABEL_COLORS[lower]];
  }
  const keys = Object.keys(LABEL_COLORS);
  let hash = 0;
  for (let i = 0; i < lower.length; i++) {
    hash = (hash * 31 + lower.charCodeAt(i)) >>> 0;
  }
  return LABEL_COLORS[keys[hash % keys.length]];
}
