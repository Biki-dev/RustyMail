import type { EmailAddress } from '../types/mail';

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
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();

  if (sameDay) {
    return date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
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
  return new Date(ms).toLocaleString([], {
    weekday: 'short',
    year: 'numeric',
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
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
