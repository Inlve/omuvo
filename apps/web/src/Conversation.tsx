import { Button } from '@omuvo/ui';
import {
  isValidElement,
  lazy,
  memo,
  Suspense,
  type ReactNode,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { ChevronRight, ListChecks, type LucideIcon, Quote, Sparkles, Terminal } from 'lucide-react';
import Markdown, { type Components } from 'react-markdown';
import rehypeHighlight from 'rehype-highlight';
import remarkGfm from 'remark-gfm';
import type { Earlier, Interaction, TimelineItem as TimelineEntry } from '@omuvo/protocol/v1';
import { CodeBlockActions, MessageCopyAction } from './CodeBlockActions';
import { ConversationFind } from './ConversationFind';
import { workbenchLabels as labels } from './workbenchLabels';
import type { ReadingPosition, ReadingPositions } from './workbenchPreferences';

function CodeBlock({ children }: { children?: ReactNode }) {
  const pre = useRef<HTMLPreElement>(null);
  const className: unknown = isValidElement<{ className?: unknown }>(children)
    ? children.props.className
    : undefined;
  const language =
    typeof className === 'string' ? className.match(/(?:^| )language-(\S+)/)?.[1] : undefined;

  return (
    <div className="code-block my-3 overflow-hidden rounded-lg border border-solid border-default">
      <div className="flex items-center justify-between gap-1 bg-sidebar py-1 pr-2 pl-3 font-code text-xs text-secondary tabular-nums">
        <span>{language || labels.codeLabel}</span>
        <CodeBlockActions getText={() => pre.current?.textContent || ''} />
      </div>
      <pre ref={pre} className="bg-terminal p-3 text-[13px]">
        {children}
      </pre>
    </div>
  );
}

const components: Components = {
  pre: CodeBlock,
  a: ({ children }) => <span className="text-primary underline">{children}</span>,
  img: ({ alt }) => (
    <span className="text-secondary">
      {alt ? `[${labels.imageLabel}：${alt}]` : `[${labels.imageLabel}]`}
    </span>
  ),
  table: ({ children }) => (
    <div className="overflow-auto">
      <table>{children}</table>
    </div>
  ),
};

const MathMarkdown = lazy(() => import('./MathMarkdown'));

const remarkPlugins = [remarkGfm];
const streamingRehypePlugins: never[] = [];
const rehypePlugins = [rehypeHighlight];

const RenderMarkdown = memo(function RenderMarkdown({
  text,
  streaming,
}: {
  text: string;
  streaming?: boolean;
}) {
  const content = (
    <Markdown
      skipHtml
      remarkPlugins={remarkPlugins}
      rehypePlugins={streaming ? streamingRehypePlugins : rehypePlugins}
      components={components}
    >
      {text}
    </Markdown>
  );
  return (
    <div className="markdown text-sm leading-[1.65] wrap-anywhere">
      {!streaming && text.includes('$') ? (
        <Suspense fallback={content}>
          <MathMarkdown text={text} components={components} />
        </Suspense>
      ) : (
        content
      )}
    </div>
  );
});

const activity: Record<
  Exclude<TimelineEntry['kind'], 'user' | 'assistant'>,
  readonly [string, LucideIcon]
> = {
  reasoning_summary: [labels.reasoningSummary, Sparkles],
  plan: [labels.planTitle, ListChecks],
  tool: [labels.toolCall, Terminal],
  diff: [labels.codeChanges, ListChecks],
  attachment: [labels.attachmentTitle, Terminal],
  unknown: [labels.eventTitle, Terminal],
};

const entryStatus: Partial<Record<TimelineEntry['status'], string>> = {
  streaming: labels.stepRunning,
  failed: labels.sessionActivity.failed,
  cancelled: labels.cancelled,
};

const stepStatus = {
  pending: labels.stepPending,
  running: labels.stepRunning,
  completed: labels.stepCompleted,
  unknown: labels.stepUnknown,
};

function Truncation({ truncated }: { truncated: boolean }) {
  return truncated ? (
    <small className="my-1 block text-xs text-secondary">{labels.truncated}</small>
  ) : null;
}

type Plan = Extract<TimelineEntry, { kind: 'plan' }>;

export function PlanStepsTray({ plan }: { plan: Plan }) {
  const steps = plan.steps;
  const current =
    steps?.find((step) => step.status === 'running') ??
    steps?.find((step) => step.status === 'pending');
  return (
    <details className="group/plan max-h-[20vh] overflow-auto rounded-md border border-solid border-subtle bg-elevated px-2 font-code text-xs leading-[22px] wrap-anywhere">
      <summary className="flex h-[26px] cursor-pointer items-center gap-2 whitespace-nowrap group-open/plan:[&_svg]:rotate-90">
        <ChevronRight size={14} />
        <span className="size-1.5 flex-none rounded-full bg-accent-running" />
        {labels.planTitle}
        {steps?.length ? (
          <>
            {' '}
            · {steps.filter((step) => step.status === 'completed').length}/{steps.length}
          </>
        ) : null}
        <span className="truncate text-secondary">{current?.text ?? plan.text}</span>
      </summary>
      {plan.text && <RenderMarkdown text={plan.text} streaming={plan.status === 'streaming'} />}
      {steps?.length ? (
        <ol className="mt-1 mb-2 pl-6 group-open/plan:list-none [&_small]:text-secondary">
          {steps.map((step, index) => (
            <li key={index}>
              <span aria-label={stepStatus[step.status]} role="img">
                {{ completed: '✓', running: '●', pending: '○', unknown: '?' }[step.status]}
              </span>{' '}
              {step.text}
            </li>
          ))}
        </ol>
      ) : null}
      <Truncation truncated={plan.truncated} />
    </details>
  );
}

function ToolCallBlock({
  item,
  located,
}: {
  item: Extract<TimelineEntry, { kind: 'tool' }>;
  located: boolean;
}) {
  return (
    <details className="timeline-activity font-code tabular-nums" open={located || undefined}>
      <summary>
        <ChevronRight size={14} />
        <Terminal size={15} />
        <span title={item.title}>{item.title || activity.tool[0]}</span>
        <small>{entryStatus[item.status]}</small>
      </summary>
      <p className="my-1 text-xs wrap-anywhere text-secondary">{item.toolKind}</p>
      <pre className="my-2 max-h-60 overflow-auto rounded-md bg-terminal p-2 wrap-anywhere whitespace-pre-wrap">
        {item.text || labels.emptyTool}
        {item.exitCode !== undefined && '\n' + labels.exitCode + ' ' + item.exitCode}
      </pre>
      <Truncation truncated={item.truncated} />
    </details>
  );
}

function TurnAnchorRail({
  items,
  onSelect,
}: {
  items: TimelineEntry[];
  onSelect: (itemId: string) => void;
}) {
  const turns = new Map<string, string>();
  for (const item of items) if (!turns.has(item.turnId)) turns.set(item.turnId, item.itemId);
  return (
    <nav
      aria-label={labels.turnNavigation}
      className="absolute top-1/2 right-2 grid max-h-[60%] -translate-y-1/2 overflow-auto [scrollbar-width:none]"
    >
      {Array.from(turns, ([turnId, itemId], index) => (
        <Button
          key={turnId}
          className="size-5 min-h-0 bg-transparent p-0 text-muted after:size-[5px] after:rounded-full after:bg-current hover:text-primary focus-visible:-outline-offset-2"
          type="button"
          aria-label={labels.locateTurn(index + 1)}
          onClick={() => onSelect(itemId)}
        />
      ))}
    </nav>
  );
}

const foldLength = 3500;
const previewLength = 1200;

const TimelineItem = memo(function TimelineItem({
  agentName,
  item,
  onChangeSelect,
  onQuote,
  onEdit,
  located,
}: {
  agentName: string;
  item: TimelineEntry;
  onChangeSelect: (opener: HTMLButtonElement, itemId: string) => void;
  onQuote: (text: string) => void;
  onEdit?: (text: string) => void;
  located: boolean;
}) {
  const [expanded, setExpanded] = useState<boolean>();
  if (item.kind === 'user' || item.kind === 'assistant') {
    const assistant = item.kind === 'assistant';
    const mayFold = item.status !== 'streaming' && item.text.length > foldLength;
    const folded = mayFold && !located && !expanded;
    const text = folded ? item.text.slice(0, previewLength).toWellFormed() + '…' : item.text;
    return (
      <article
        aria-label={assistant ? agentName : labels.you}
        className={
          assistant
            ? 'assistant-message min-w-0'
            : 'ml-auto w-fit max-w-[min(88%,620px)] rounded-lg bg-user-bubble px-3 py-2 text-sm leading-relaxed wrap-anywhere whitespace-pre-wrap'
        }
      >
        {assistant && (
          <div className="mb-2 flex items-center gap-2 text-[13px] font-semibold [&_svg]:text-secondary">
            <Sparkles size={15} /> {agentName}
          </div>
        )}
        {assistant ? (
          <RenderMarkdown text={text} streaming={item.status === 'streaming'} />
        ) : (
          <span>{text}</span>
        )}
        <Truncation truncated={item.truncated} />
        {item.text && item.status !== 'streaming' && (
          <div
            className="message-actions mt-1.5 flex flex-wrap gap-1"
            aria-label={labels.messageActions}
          >
            {mayFold && !located && (
              <Button type="button" aria-expanded={!folded} onClick={() => setExpanded(folded)}>
                {folded ? labels.expandMessage : labels.collapseMessage}
              </Button>
            )}
            <MessageCopyAction text={item.text} />
            <Button type="button" onClick={() => onQuote(item.text)}>
              <Quote size={14} aria-hidden="true" /> {labels.quoteMessage}
            </Button>
            {!assistant && !item.truncated && onEdit && (
              <Button type="button" onClick={() => onEdit(item.text)}>
                {labels.editMessage}
              </Button>
            )}
          </div>
        )}
      </article>
    );
  }
  if (item.kind === 'diff') {
    return (
      <Button
        type="button"
        className="max-w-full wrap-anywhere"
        onClick={(event) => onChangeSelect(event.currentTarget, item.itemId)}
      >
        <ListChecks size={15} /> {labels.showChanges} {item.pathLabel}
      </Button>
    );
  }

  if (item.kind === 'tool') return <ToolCallBlock item={item} located={located} />;
  const [label, Icon] = activity[item.kind];
  const title = item.kind === 'attachment' || item.kind === 'unknown' ? item.label : undefined;
  return (
    <details className="timeline-activity" open={located || undefined}>
      <summary>
        <ChevronRight size={14} />
        <Icon size={15} />
        <span>{title || label}</span>
        <small>{entryStatus[item.status]}</small>
      </summary>
      {(item.kind === 'plan' || item.kind === 'reasoning_summary') && item.text && (
        <RenderMarkdown text={item.text} />
      )}
      {item.kind === 'plan' && Boolean(item.steps?.length) && (
        <ol className="mt-1 mb-2 pl-6 group-open/plan:list-none [&_small]:text-secondary">
          {item.steps?.map((step, index) => (
            <li key={index}>
              {step.text} <small>{stepStatus[step.status]}</small>
            </li>
          ))}
        </ol>
      )}
      {item.kind === 'attachment' && item.mediaType && <pre>{item.mediaType}</pre>}
      <Truncation truncated={item.truncated} />
    </details>
  );
});

type HistoryStatus = {
  earlier: Earlier;
  mayLoad: boolean;
  loading?: boolean;
  failed?: boolean;
  shifted?: boolean;
  atLimit: boolean;
  loadEarlier: () => Promise<void>;
};

function timelineElements(node: HTMLDivElement) {
  return Array.from(node.querySelectorAll<HTMLElement>('[data-timeline-item]'));
}

function whenVisible(node: HTMLDivElement) {
  return (
    document.visibilityState === 'visible' &&
    document.hasFocus() &&
    node.clientWidth > 0 &&
    node.clientHeight > 0 &&
    getComputedStyle(node).visibility === 'visible' &&
    !node.closest('[inert]')
  );
}

export function Conversation({
  sessionId,
  readingPositions,
  initialReadingPosition,
  onReadingPosition,
  onReadLatest,
  agentName,
  items,
  liveItems,
  history,
  running,
  requests,
  synchronized,
  activePlanId,
  onChangeSelect,
  onQuote,
  onEdit,
  children,
}: {
  sessionId: string;
  readingPositions: ReadingPositions;
  initialReadingPosition?: ReadingPosition;
  onReadingPosition: (sessionId: string, itemId?: string, offset?: number) => void;
  onReadLatest: () => void;
  agentName: string;
  items: TimelineEntry[];
  liveItems: TimelineEntry[];
  history: HistoryStatus;
  running: boolean;
  requests: Interaction[];
  synchronized: boolean;
  activePlanId?: string;
  onChangeSelect: (opener: HTMLButtonElement, itemId: string) => void;
  onQuote: (text: string) => void;
  onEdit?: (text: string) => void;
  children?: ReactNode;
}) {
  const requestCount = requests.length;
  const previous = useRef(requests);
  const [closed, setClosed] = useState<Pick<Interaction, 'interactionId' | 'kind' | 'turnId'>[]>(
    [],
  );
  useEffect(() => {
    if (!synchronized) return;
    const finished = previous.current.filter(
      (old) => !requests.some((next) => next.interactionId === old.interactionId),
    );
    previous.current = requests;
    if (finished.length)
      setClosed((history) =>
        [
          ...history,
          ...finished.map(({ interactionId, kind, turnId }) => ({ interactionId, kind, turnId })),
        ].slice(-128),
      );
  }, [requests, synchronized]);
  const visibleItems = useMemo(
    () => (activePlanId ? items.filter((item) => item.itemId !== activePlanId) : items),
    [activePlanId, items],
  );
  const scrollFrame = useRef<number | null>(null);
  const viewport = useRef<HTMLDivElement>(null);
  const timeline = useRef<HTMLDivElement>(null);
  const restoredScrollTop = useRef<number | undefined>(undefined);
  const pendingAnchor = useRef(readingPositions.get(sessionId)?.itemId);
  const [observedReadingStatus, setReadingStatus] = useState(() => readingPositions.get(sessionId));
  const readingStatus =
    initialReadingPosition && readingPositions.get(sessionId) === initialReadingPosition
      ? initialReadingPosition
      : observedReadingStatus;
  const [resultId, setResultId] = useState<string>();
  const locateItem = useRef<string | null>(null);
  const marker = useMemo(
    () =>
      JSON.stringify([
        requestCount,
        liveItems.map((item) => [
          item.itemId,
          item.kind,
          item.status,
          item.truncated,
          'text' in item ? item.text?.length : 0,
          item.kind === 'tool' ? item.exitCode : undefined,
          item.kind === 'plan'
            ? item.steps?.map(({ status, text }) => [status, text.length])
            : undefined,
        ]),
      ]),
    [liveItems, requestCount],
  );
  const newOutput = Boolean(
    readingStatus && !readingStatus.follow && readingStatus.latest !== marker,
  );

  function remember(node: HTMLDivElement, follow: boolean) {
    pendingAnchor.current = undefined;
    const top = node.getBoundingClientRect().top;
    const first = follow
      ? undefined
      : timelineElements(node).find((item) => item.getBoundingClientRect().bottom > top);
    const lastRead = !follow && newOutput ? readingPositions.get(sessionId)?.latest : marker;
    const position = {
      follow,
      itemId: first?.dataset.timelineItem,
      offset: first ? first.getBoundingClientRect().top - top : 0,
      latest: lastRead,
    };
    readingPositions.delete(sessionId);
    readingPositions.set(sessionId, position);
    onReadingPosition(sessionId, position.itemId, position.offset);
    if (readingStatus?.follow !== follow || readingStatus?.latest !== lastRead) {
      setReadingStatus(position);
    }
    if (readingPositions.size > 64) {
      const oldest = readingPositions.keys().next();
      if (!oldest.done) readingPositions.delete(oldest.value);
    }
  }

  function restoreLocatedItem(itemId: string) {
    const node = viewport.current;
    if (!node || !whenVisible(node)) return false;
    const item = timelineElements(node).find(({ dataset }) => dataset.timelineItem === itemId);
    locateItem.current = null;
    if (!item) return false;
    node.scrollTop += item.getBoundingClientRect().top - node.getBoundingClientRect().top;
    restoredScrollTop.current = node.scrollTop;
    remember(node, false);
    return true;
  }

  const restore = useEffectEvent(() => {
    const node = viewport.current;
    if (!node || !whenVisible(node)) return;
    if (locateItem.current !== null && restoreLocatedItem(locateItem.current)) return;
    const position = readingPositions.get(sessionId);
    const before = node.scrollTop;
    if (!position || position.follow) {
      node.scrollTop = node.scrollHeight;
      if (node.scrollTop !== before) restoredScrollTop.current = node.scrollTop;
      onReadLatest();
      return;
    }
    const item = timelineElements(node).find(
      ({ dataset }) => dataset.timelineItem === position.itemId,
    );
    node.scrollTop = item
      ? node.scrollTop +
        item.getBoundingClientRect().top -
        node.getBoundingClientRect().top -
        position.offset
      : 0;
    if (node.scrollTop !== before) restoredScrollTop.current = node.scrollTop;
  });

  const loadForAnchor = useEffectEvent(() => {
    const anchor = pendingAnchor.current;
    if (!anchor) return;
    if (items.some(({ itemId }) => itemId === anchor)) {
      pendingAnchor.current = undefined;
    } else if (history.mayLoad && !history.loading && !history.failed) {
      void history.loadEarlier();
    }
  });

  const acceptInitialPosition = useEffectEvent(() => {
    if (initialReadingPosition && readingPositions.get(sessionId) === initialReadingPosition) {
      pendingAnchor.current = initialReadingPosition.itemId;
      restore();
    }
  });

  useLayoutEffect(() => {
    acceptInitialPosition();
  }, [initialReadingPosition]);

  useEffect(() => {
    loadForAnchor();
  }, [history.mayLoad, history.loading, history.failed, initialReadingPosition, items]);

  useLayoutEffect(() => {
    restore();
  }, [
    history.earlier,
    history.loading,
    items,
    onReadLatest,
    readingPositions,
    requestCount,
    resultId,
    running,
    sessionId,
  ]);

  useEffect(() => {
    const node = viewport.current;
    if (!node) return;
    const resize = new ResizeObserver(restore);
    resize.observe(node);
    if (timeline.current) resize.observe(timeline.current);
    document.addEventListener('visibilitychange', restore);
    window.addEventListener('focus', restore);
    return () => {
      if (scrollFrame.current !== null) {
        cancelAnimationFrame(scrollFrame.current);
        scrollFrame.current = null;
      }
      resize.disconnect();
      document.removeEventListener('visibilitychange', restore);
      window.removeEventListener('focus', restore);
    };
  }, []);

  function locate(itemId?: string) {
    locateItem.current = itemId ?? null;
    if (itemId && itemId === resultId) restoreLocatedItem(itemId);
    else setResultId(itemId);
  }

  function loadEarlier() {
    const node = viewport.current;
    if (node && whenVisible(node)) remember(node, false);
    void history.loadEarlier();
  }

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <ConversationFind items={visibleItems} resultId={resultId} onSelect={locate} />
      <div
        ref={viewport}
        data-reading-viewport=""
        className="min-h-0 flex-1 overflow-auto overscroll-contain [overflow-anchor:none]"
        onScroll={(event) => {
          const node = event.currentTarget;
          if (!whenVisible(node)) return;
          const restored = restoredScrollTop.current === node.scrollTop;
          restoredScrollTop.current = undefined;
          if (restored) return;
          if (scrollFrame.current !== null) return;
          scrollFrame.current = requestAnimationFrame(() => {
            scrollFrame.current = null;
            if (!whenVisible(node)) return;
            const follow = node.scrollHeight - node.scrollTop - node.clientHeight < 48;
            remember(node, follow);
            if (follow) onReadLatest();
          });
        }}
      >
        <div
          ref={timeline}
          className="mx-auto flex max-w-(--content-width) flex-col gap-[18px] pt-3 pr-8 pb-4 pl-4"
        >
          {history.earlier !== 'none' && (
            <div className="flex flex-wrap items-center gap-2">
              {history.mayLoad && (
                <Button
                  type="button"
                  className="text-xs"
                  onClick={loadEarlier}
                  disabled={history.loading}
                >
                  {history.loading ? labels.loadingEarlier : labels.loadEarlier}
                </Button>
              )}
              <p
                className="my-1 block text-xs text-secondary"
                role={history.failed ? 'alert' : undefined}
              >
                {history.failed
                  ? labels.earlierError
                  : history.shifted
                    ? labels.earlierShifted
                    : history.atLimit
                      ? labels.earlierLimit
                      : labels.earlierCoverage}
              </p>
            </div>
          )}
          {visibleItems.map((item, index) => (
            <div
              key={item.itemId}
              data-timeline-item={item.itemId}
              className="min-w-0 data-located:rounded-md data-located:outline-2 data-located:outline-offset-4 data-located:outline-focus"
              data-located={item.itemId === resultId || undefined}
            >
              <TimelineItem
                agentName={agentName}
                item={item}
                onChangeSelect={onChangeSelect}
                onQuote={onQuote}
                onEdit={onEdit}
                located={item.itemId === resultId}
              />
              {visibleItems[index + 1]?.turnId !== item.turnId &&
                closed
                  .filter((record) => record.turnId === item.turnId)
                  .map((record) => (
                    <small
                      className="block font-code text-[11px] leading-6 text-secondary tabular-nums"
                      key={record.interactionId}
                    >
                      {record.kind === 'approval' ? labels.approvalClosed : labels.questionClosed}
                    </small>
                  ))}
            </div>
          ))}
          {children}
          {running && (
            <div className="flex items-center gap-2 text-[13px] text-secondary" role="status">
              <span className="size-1.5 animate-pulse rounded-full bg-focus" />{' '}
              {labels.agentThinking(agentName)}
            </div>
          )}
        </div>
      </div>
      <TurnAnchorRail items={visibleItems} onSelect={restoreLocatedItem} />
      {newOutput && (
        <Button
          className="absolute right-5 bottom-3 z-1 bg-elevated shadow-overlay"
          type="button"
          onClick={() => {
            const node = viewport.current;
            if (!node || !whenVisible(node)) return;
            node.scrollTop = node.scrollHeight;
            remember(node, true);
            onReadLatest();
          }}
        >
          {labels.newOutput}
        </Button>
      )}
    </div>
  );
}
