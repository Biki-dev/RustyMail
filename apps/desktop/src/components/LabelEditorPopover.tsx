import React, { useEffect, useRef, useState } from 'react';
import { getLabelPalette } from '../utils/format';
import { CheckIcon, XIcon } from './Icons';

interface LabelEditorPopoverProps {
  availableLabels: string[];
  selectedLabels: string[];
  onToggleLabel: (label: string) => void;
  onCreateLabel: (name: string) => void;
  onDeleteLabel: (label: string) => void;
  onClose: () => void;
}

export const LabelEditorPopover: React.FC<LabelEditorPopoverProps> = ({
  availableLabels,
  selectedLabels,
  onToggleLabel,
  onCreateLabel,
  onDeleteLabel,
  onClose,
}) => {
  const [query, setQuery] = useState('');
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  const trimmed = query.trim();
  const filtered = availableLabels.filter((label) =>
    label.toLowerCase().includes(trimmed.toLowerCase()),
  );
  const exactExists = availableLabels.some(
    (label) => label.toLowerCase() === trimmed.toLowerCase(),
  );

  const handleCreate = () => {
    if (!trimmed) return;
    onCreateLabel(trimmed);
    setQuery('');
  };

  return (
    <div
      className="popover label-editor-popover"
      role="dialog"
      aria-label="Message labels"
      onClick={(e) => e.stopPropagation()}
    >
      <div className="popover-header">
        <span className="popover-title">Message labels</span>
        <div className="popover-header-right">
          <span className="popover-count">{selectedLabels.length} selected</span>
          <button
            type="button"
            className="popover-close-btn"
            aria-label="Close label editor"
            onClick={onClose}
          >
            <XIcon size={14} />
          </button>
        </div>
      </div>

      <div className="label-search-wrap">
        <input
          ref={inputRef}
          type="text"
          className="label-search-input"
          placeholder="Find or create a label..."
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && trimmed && !exactExists) {
              e.preventDefault();
              handleCreate();
            } else if (e.key === 'Escape') {
              e.preventDefault();
              onClose();
            }
          }}
        />
      </div>

      <div className="popover-list">
        {filtered.map((label) => {
          const checked = selectedLabels.some(
            (s) => s.toLowerCase() === label.toLowerCase(),
          );
          const palette = getLabelPalette(label);
          return (
            <div key={label} className="popover-option-row">
              <button
                type="button"
                className="label-delete-btn"
                aria-label={`Delete label ${label}`}
                title={`Delete "${label}" permanently`}
                onClick={(e) => {
                  e.stopPropagation();
                  onDeleteLabel(label);
                }}
              >
                <XIcon size={12} />
              </button>
              <button
                type="button"
                className="popover-option"
                role="checkbox"
                aria-checked={checked}
                onClick={() => onToggleLabel(label)}
              >
                <span
                  className="label-chip"
                  style={{ backgroundColor: palette.bg, color: palette.fg }}
                >
                  {label}
                </span>
                <span className={`checkbox-box ${checked ? 'checked' : ''}`}>
                  {checked && <CheckIcon size={11} />}
                </span>
              </button>
            </div>
          );
        })}

        {trimmed.length > 0 && !exactExists && (
          <button
            type="button"
            className="popover-option create-label-opt"
            onClick={handleCreate}
          >
            <span>Create &ldquo;{trimmed}&rdquo;</span>
          </button>
        )}

        {filtered.length === 0 && trimmed.length === 0 && (
          <div className="popover-empty">Type to create your first label</div>
        )}
      </div>
    </div>
  );
};
