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
import 'highlight.js/styles/github.css';
import type { Earlier, TimelineItem as TimelineEntry } from '@omuvo/protocol/v1';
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
    <div className="code-block">
      <div className="code-tools">
        <span>{language || '代码'}</span>
        <CodeBlockActions getText={() => pre.current?.textContent || ''} />
      </div>
      <pre ref={pre}>{children}</pre>
    </div>
  );
}

const components: Components = {
  pre: CodeBlock,
  a: ({ children }) => <span className="markdown-link">{children}</span>,
  img: ({ alt }) => <span className="markdown-image">{alt ? `[图片：${alt}]` : '[图片]'}</span>,
  table: ({ children }) => (
    <div className="table-scroll">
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
    <div className="markdown">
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
  reasoning_summary: ['推理摘要', Sparkles],
  plan: ['执行计划', ListChecks],
  tool: ['工具调用', Terminal],
  diff: ['代码改动', ListChecks],
  attachment: ['附件', Terminal],
  unknown: ['事件', Terminal],
};

const entryStatus: Partial<Record<TimelineEntry['status'], string>> = {
  streaming: '进行中',
  failed: '失败',
  cancelled: '已取消',
};

const stepStatus = {
  pending: '待处理',
  running: '进行中',
  completed: '已完成',
  unknown: '未知',
};

function Truncation({ truncated }: { truncated: boolean }) {
  return truncated ? <small className="timeline-note">输出已截断</small> : null;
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
  onChangeSelect: (itemId: string) => void;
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
        aria-label={assistant ? agentName : '你'}
        className={assistant ? 'assistant-message' : 'user-message'}
      >
        {assistant && (
          <div className="assistant-label">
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
          <div className="message-actions" aria-label={labels.messageActions}>
            {mayFold && !located && (
              <button type="button" aria-expanded={!folded} onClick={() => setExpanded(folded)}>
                {folded ? labels.expandMessage : labels.collapseMessage}
              </button>
            )}
            <MessageCopyAction text={item.text} />
            <button type="button" onClick={() => onQuote(item.text)}>
              <Quote size={14} aria-hidden="true" /> {labels.quoteMessage}
            </button>
            {!assistant && !item.truncated && onEdit && (
              <button type="button" onClick={() => onEdit(item.text)}>
                {labels.editMessage}
              </button>
            )}
          </div>
        )}
      </article>
    );
  }
  if (item.kind === 'diff') {
    return (
      <button
        type="button"
        className="workbench-button timeline-change"
        onClick={() => onChangeSelect(item.itemId)}
      >
        <ListChecks size={15} /> {labels.showChanges} {item.pathLabel}
      </button>
    );
  }

  const [label, Icon] = activity[item.kind];
  const title =
    item.kind === 'tool'
      ? item.title
      : item.kind === 'attachment' || item.kind === 'unknown'
        ? item.label
        : undefined;
  return (
    <details className="activity" open={located || undefined}>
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
        <ol className="plan-steps">
          {item.steps?.map((step, index) => (
            <li key={index}>
              {step.text} <small>{stepStatus[step.status]}</small>
            </li>
          ))}
        </ol>
      )}
      {item.kind === 'tool' && (
        <>
          <p className="tool-kind">{item.toolKind}</p>
          <pre>
            {item.text || '暂无输出'}
            {item.exitCode !== undefined && '\n退出码 ' + item.exitCode}
          </pre>
        </>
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
    node.clientHeight > 0 &&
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
  requestCount,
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
  requestCount: number;
  onChangeSelect: (itemId: string) => void;
  onQuote: (text: string) => void;
  onEdit?: (text: string) => void;
  children?: ReactNode;
}) {
  const viewport = useRef<HTMLDivElement>(null);
  const timeline = useRef<HTMLDivElement>(null);
  const restoredScrollTop = useRef<number | undefined>(undefined);
  const scrollFrame = useRef<number | null>(null);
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
    if (node) remember(node, false);
    void history.loadEarlier();
  }

  return (
    <div className="conversation-shell">
      <ConversationFind items={items} resultId={resultId} onSelect={locate} />
      <div
        ref={viewport}
        className="conversation"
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
        <div ref={timeline} className="timeline">
          {history.earlier !== 'none' && (
            <div className="earlier-history">
              {history.mayLoad && (
                <button
                  type="button"
                  className="workbench-button"
                  onClick={loadEarlier}
                  disabled={history.loading}
                >
                  {history.loading ? labels.loadingEarlier : labels.loadEarlier}
                </button>
              )}
              <p className="timeline-note" role={history.failed ? 'alert' : undefined}>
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
          {items.map((item) => (
            <div
              key={item.itemId}
              data-timeline-item={item.itemId}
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
            </div>
          ))}
          {children}
          {running && (
            <div className="thinking" role="status">
              <span /> {agentName} 正在处理
            </div>
          )}
        </div>
      </div>
      {newOutput && (
        <button
          className="workbench-button jump-to-latest"
          type="button"
          onClick={() => {
            const node = viewport.current;
            if (!node) return;
            node.scrollTop = node.scrollHeight;
            remember(node, true);
            onReadLatest();
          }}
        >
          {labels.newOutput}
        </button>
      )}
    </div>
  );
}
