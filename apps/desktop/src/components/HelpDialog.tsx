import React, { useEffect } from 'react';
import { XIcon } from './Icons';

interface HelpDialogProps {
  open: boolean;
  onClose: () => void;
}

const SHORTCUTS: Array<{ keys: string; description: string }> = [
  { keys: 'j / ↓', description: 'Next message' },
  { keys: 'k / ↑', description: 'Previous message' },
  { keys: 'Enter', description: 'Open selected message' },
  { keys: 'u', description: 'Mark as unread' },
  { keys: 's', description: 'Star or unstar message' },
  { keys: 'e', description: 'Archive message' },
  { keys: '#', description: 'Move message to Trash' },
  { keys: '/', description: 'Search local mail' },
  { keys: '\\', description: 'Toggle reading pane' },
  { keys: '?', description: 'Show keyboard shortcuts' },
];

export const HelpDialog: React.FC<HelpDialogProps> = ({ open, onClose }) => {
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        onClose();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [open, onClose]);

  if (!open) return null;

  return (
    <div
      className="dialog-backdrop"
      role="presentation"
      onClick={onClose}
    >
      <div
        className="help-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="shortcuts-dialog-title"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="dialog-header">
          <h2 id="shortcuts-dialog-title" className="dialog-title">
            Keyboard shortcuts
          </h2>
          <button
            type="button"
            className="popover-close-btn"
            aria-label="Close shortcuts dialog"
            onClick={onClose}
          >
            <XIcon size={16} />
          </button>
        </div>

        <div className="shortcuts-list">
          {SHORTCUTS.map((item) => (
            <div key={item.keys} className="shortcut-row">
              <span className="shortcut-desc">{item.description}</span>
              <kbd className="shortcut-kbd">{item.keys}</kbd>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
};
