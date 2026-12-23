import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { ChevronDown, ChevronUp, Search } from 'lucide-react';
import type { TimelineItem } from '@omuvo/protocol/v1';
import { findTimelineItems } from './conversationReading';
import { workbenchLabels as labels } from './workbenchLabels';

export function ConversationFind({
  items,
  resultId,
  onSelect,
}: {
  items: TimelineItem[];
  resultId?: string;
  onSelect: (itemId?: string) => void;
}) {
  const [query, setQuery] = useState('');
  const [finding, setFinding] = useState(false);
  const opener = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef(false);
  const matches = useMemo(() => findTimelineItems(items, query), [items, query]);
  const index = matches.findIndex(({ itemId }) => itemId === resultId);

  useLayoutEffect(() => {
    if (!finding && returnFocus.current) {
      returnFocus.current = false;
      opener.current?.focus();
    }
  }, [finding]);

  function locate(direction: 1 | -1) {
    if (!matches.length) return;
    const start = index < 0 && direction < 0 ? 0 : index;
    onSelect(matches[(start + direction + matches.length) % matches.length].itemId);
  }

  function close() {
    returnFocus.current = true;
    setFinding(false);
    setQuery('');
    onSelect(undefined);
  }

  return (
    <div className="conversation-tools">
      {finding ? (
        <form
          className="conversation-find"
          role="search"
          onSubmit={(event) => {
            event.preventDefault();
            locate(1);
          }}
          onKeyDown={(event) => {
            if (event.key === 'Escape' && !event.nativeEvent.isComposing) close();
          }}
        >
          <input
            type="search"
            aria-label={labels.findMessages}
            placeholder={labels.findLoadedMessages}
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
              onSelect(undefined);
            }}
            maxLength={256}
            autoFocus
          />
          <output aria-live="polite">
            {query.trim() && labels.findCount(index + 1, matches.length)}
          </output>
          <button
            type="button"
            aria-label={labels.previousMatch}
            disabled={!matches.length}
            onClick={() => locate(-1)}
          >
            <ChevronUp size={16} />
          </button>
          <button type="submit" aria-label={labels.nextMatch} disabled={!matches.length}>
            <ChevronDown size={16} />
          </button>
          <button type="button" onClick={close}>
            {labels.close}
          </button>
        </form>
      ) : (
        <button
          ref={opener}
          className="workbench-button"
          type="button"
          onClick={() => setFinding(true)}
        >
          <Search size={14} /> {labels.findMessages}
        </button>
      )}
    </div>
  );
}
