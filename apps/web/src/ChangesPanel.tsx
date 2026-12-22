import { useEffect, useId, useRef } from 'react';
import { GitCompare, X } from 'lucide-react';
import type { TimelineItem } from '@omuvo/protocol/v1';
import { workbenchLabels as labels } from './workbenchLabels';

type Change = Extract<TimelineItem, { kind: 'diff' }>;

export function ChangesPanel({
  entries,
  selectedId,
  onSelect,
  onClose,
}: {
  entries: Change[];
  selectedId: string;
  onSelect: (itemId: string) => void;
  onClose: () => void;
}) {
  const title = useId();
  const close = useRef<HTMLButtonElement>(null);
  const current = entries.find(({ itemId }) => itemId === selectedId) ?? entries[0];

  useEffect(() => {
    close.current?.focus();
  }, []);

  return (
    <aside
      className="changes-panel"
      id="session-changes"
      aria-labelledby={title}
      onKeyDown={(event) => {
        if (event.key === 'Escape') onClose();
      }}
    >
      <header className="workbench-dialog-header">
        <h2 id={title}>
          <GitCompare size={16} /> {labels.changes}
        </h2>
        <button
          ref={close}
          type="button"
          className="icon-button"
          aria-label={labels.close}
          onClick={onClose}
        >
          <X size={17} />
        </button>
      </header>
      {entries.length > 1 && (
        <select
          aria-label={labels.changes}
          value={current.itemId}
          onChange={(event) => onSelect(event.target.value)}
        >
          {entries.map((entry, index) => (
            <option value={entry.itemId} key={entry.itemId}>
              {entry.pathLabel || labels.changes + ' ' + (index + 1)}
            </option>
          ))}
        </select>
      )}
      {entries.length === 1 && current.pathLabel && <p>{current.pathLabel}</p>}
      <pre className="changes-patch" aria-label={labels.showChanges} tabIndex={0}>
        {(current.text || labels.unavailableDiff).split('\n').map((line, index) => (
          <span
            className={
              line.startsWith('+') ? 'added' : line.startsWith('-') ? 'removed' : undefined
            }
            key={index}
          >
            {line || '\u00a0'}
          </span>
        ))}
      </pre>
      {current.truncated && <p className="timeline-note">输出已截断</p>}
    </aside>
  );
}
