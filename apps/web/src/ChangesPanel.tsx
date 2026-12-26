import { Badge, IconButton, SegmentedTabs, Select, StatusPill } from '@omuvo/ui';
import { PanelRightClose } from 'lucide-react';
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import type { TimelineItem } from '@omuvo/protocol/v1';
import { workbenchLabels as labels } from './workbenchLabels';

type Entry = Extract<TimelineItem, { kind: 'diff' | 'tool' }>;

const statuses = {
  streaming: labels.stepRunning,
  completed: labels.stepCompleted,
  failed: labels.sessionActivity.failed,
  cancelled: labels.cancelled,
  unknown: labels.stepUnknown,
};

function entryName(item: Entry, index: number) {
  const title =
    item.kind === 'diff' ? item.pathLabel || labels.changes : item.title || labels.toolCall;
  return `${index + 1} · ${title}`;
}

function Patch({ text }: { text: string }) {
  return (
    <pre
      className="m-0 min-h-0 flex-1 overflow-auto bg-terminal p-3 leading-5"
      aria-label={labels.showChanges}
      tabIndex={0}
    >
      {text
        ? text.split('\n').map((line, index) => (
            <span
              key={index}
              className={
                line.startsWith('+') && !line.startsWith('+++ ')
                  ? 'block w-max min-w-full bg-accent-diff-add-bg text-accent-running'
                  : line.startsWith('-') && !line.startsWith('--- ')
                    ? 'block w-max min-w-full bg-accent-diff-del-bg text-accent-error'
                    : 'block w-max min-w-full'
              }
            >
              {line || '\u00a0'}
            </span>
          ))
        : labels.unavailableDiff}
    </pre>
  );
}

function useEntrySelection(entries: Entry[], initialId?: string) {
  const [selected, setSelected] = useState(initialId);
  const match = entries.find((item) => item.itemId === selected);
  if (selected !== undefined && !match) setSelected(undefined);
  return { current: match ?? entries.at(-1), onSelect: setSelected };
}

function Output({
  entries,
  current,
  onSelect,
  label,
  empty,
}: {
  entries: Entry[];
  current: Entry | undefined;
  onSelect: (id: string) => void;
  label: string;
  empty: string;
}) {
  if (!current)
    return (
      <p role="status" className="mx-3 text-secondary">
        {empty}
      </p>
    );
  return (
    <>
      <div className="grid gap-2 px-3 wrap-anywhere">
        {entries.length > 1 ? (
          <Select
            aria-label={label}
            value={current.itemId}
            onValueChange={onSelect}
            options={entries.map((entry, index) => ({
              value: entry.itemId,
              label: entryName(entry, index),
            }))}
          />
        ) : (
          <strong>{entryName(current, 0)}</strong>
        )}
        <div className="flex flex-wrap items-center gap-1.5" role="status">
          <StatusPill
            tone={
              current.status === 'failed'
                ? 'error'
                : current.status === 'streaming'
                  ? 'success'
                  : 'neutral'
            }
          >
            {statuses[current.status]}
          </StatusPill>
          {current.kind === 'tool' && (
            <>
              <Badge>{current.toolKind}</Badge>
              {current.exitCode !== undefined && (
                <Badge>
                  {labels.exitCode} {current.exitCode}
                </Badge>
              )}
            </>
          )}
          {current.truncated && <span className="text-accent-pending">{labels.truncated}</span>}
        </div>
      </div>
      {current.kind === 'diff' ? (
        <Patch key={current.itemId} text={current.text} />
      ) : (
        <pre
          key={current.itemId}
          className="m-0 min-h-0 flex-1 overflow-auto bg-terminal p-3 leading-5 wrap-anywhere whitespace-pre-wrap"
          aria-label={labels.logOutput}
          tabIndex={0}
        >
          {current.text || labels.emptyTool}
        </pre>
      )}
    </>
  );
}

type InspectorSlot = { value: string; label: string; content: ReactNode };

function Inspector({
  slots,
  initial,
  onClose,
}: {
  slots: InspectorSlot[];
  initial: string;
  onClose: () => void;
}) {
  const [section, setSection] = useState(initial);
  const active = slots.find((slot) => slot.value === section);
  const close = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    close.current?.focus();
  }, []);

  return (
    <aside
      id="session-inspector"
      aria-label={labels.inspector}
      className="flex min-w-0 w-[clamp(280px,34%,390px)] flex-col gap-3 overflow-auto bg-sidebar text-xs @max-[740px]:absolute @max-[740px]:inset-0 @max-[740px]:z-10 @max-[740px]:w-full"
      onKeyDown={(event) => {
        if (
          event.key === 'Escape' &&
          !event.defaultPrevented &&
          !event.nativeEvent.isComposing &&
          event.currentTarget.contains(event.target as Node)
        ) {
          event.preventDefault();
          onClose();
        }
      }}
    >
      <header className="flex items-center justify-between gap-2 px-3 pt-2">
        <SegmentedTabs
          aria-label={labels.inspector}
          value={section}
          options={slots}
          onValueChange={setSection}
        />
        <IconButton ref={close} aria-label={labels.close} onClick={onClose}>
          <PanelRightClose size={16} />
        </IconButton>
      </header>
      {active && (
        <section
          key={active.value}
          className="flex min-h-0 flex-1 flex-col gap-2"
          aria-label={active.label}
        >
          {active.content}
        </section>
      )}
    </aside>
  );
}

export function ChangesPanel({
  items,
  changeId,
  onClose,
}: {
  items: TimelineItem[];
  changeId?: string;
  onClose: () => void;
}) {
  const changes = items.filter((item) => item.kind === 'diff');
  const tools = items.filter((item) => item.kind === 'tool');
  const changeSelection = useEntrySelection(changes, changeId);
  const toolSelection = useEntrySelection(tools);
  return (
    <Inspector
      initial={changeId || changes.length || !tools.length ? 'diff' : 'tool'}
      onClose={onClose}
      slots={[
        {
          value: 'diff',
          label: labels.changes,
          content: (
            <Output
              entries={changes}
              {...changeSelection}
              label={labels.changes}
              empty={labels.noChanges}
            />
          ),
        },
        {
          value: 'tool',
          label: labels.taskLog,
          content: (
            <Output
              entries={tools}
              {...toolSelection}
              label={labels.taskLog}
              empty={labels.noTools}
            />
          ),
        },
      ]}
    />
  );
}
