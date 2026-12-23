import {
  isValidElement,
  memo,
  type ReactNode,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { ChevronRight, ListChecks, type LucideIcon, Sparkles, Terminal } from 'lucide-react';
import Markdown, { type Components } from 'react-markdown';
import rehypeHighlight from 'rehype-highlight';
import remarkGfm from 'remark-gfm';
import 'highlight.js/styles/github.css';
import type { Earlier, TimelineItem as TimelineEntry } from '@omuvo/protocol/v1';
import { CodeBlockActions } from './CodeBlockActions';
import { workbenchLabels as labels } from './workbenchLabels';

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

const RenderMarkdown = memo(function RenderMarkdown({ text }: { text: string }) {
  return (
    <div className="markdown">
      <Markdown
        skipHtml
        remarkPlugins={[remarkGfm]}
        rehypePlugins={[rehypeHighlight]}
        components={components}
      >
        {text}
      </Markdown>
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

function TimelineItem({
  agentName,
  item,
  onChangeSelect,
}: {
  agentName: string;
  item: TimelineEntry;
  onChangeSelect: (itemId: string) => void;
}) {
  if (item.kind === 'user') {
    return (
      <article aria-label="你" className="user-message">
        {item.text}
        <Truncation truncated={item.truncated} />
      </article>
    );
  }
  if (item.kind === 'assistant') {
    return (
      <article aria-label={agentName} className="assistant-message">
        <div className="assistant-label">
          <Sparkles size={15} /> {agentName}
        </div>
        <RenderMarkdown text={item.text} />
        <Truncation truncated={item.truncated} />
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
    <details className="activity">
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
        <pre>
          {item.text || '暂无输出'}
          {item.exitCode !== undefined && '\n退出码 ' + item.exitCode}
        </pre>
      )}
      {item.kind === 'attachment' && item.mediaType && <pre>{item.mediaType}</pre>}
      <Truncation truncated={item.truncated} />
    </details>
  );
}

type ReadingPosition = { follow: boolean; itemId?: string; offset: number; latest?: string };
export type ReadingPositions = Map<string, ReadingPosition>;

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
  onReadLatest,
  agentName,
  items,
  earlier,
  running,
  requestCount,
  onChangeSelect,
  children,
}: {
  sessionId: string;
  readingPositions: ReadingPositions;
  onReadLatest: () => void;
  agentName: string;
  items: TimelineEntry[];
  earlier: Earlier;
  running: boolean;
  requestCount: number;
  onChangeSelect: (itemId: string) => void;
  children?: ReactNode;
}) {
  const viewport = useRef<HTMLDivElement>(null);
  const restoredScrollTop = useRef<number | undefined>(undefined);
  const [readingStatus, setReadingStatus] = useState(() => readingPositions.get(sessionId));
  const marker = useMemo(
    () =>
      JSON.stringify([
        requestCount,
        items.map((item) => [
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
    [items, requestCount],
  );
  const newOutput = Boolean(
    readingStatus && !readingStatus.follow && readingStatus.latest !== marker,
  );

  function remember(node: HTMLDivElement, follow: boolean) {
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
    if (readingStatus?.follow !== follow || readingStatus?.latest !== lastRead) {
      setReadingStatus(position);
    }
    if (readingPositions.size > 64) {
      const oldest = readingPositions.keys().next();
      if (!oldest.done) readingPositions.delete(oldest.value);
    }
  }

  const restore = useEffectEvent(() => {
    const node = viewport.current;
    if (!node || !whenVisible(node)) return;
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

  useLayoutEffect(() => {
    restore();
  }, [earlier, items, onReadLatest, readingPositions, requestCount, running, sessionId]);

  useEffect(() => {
    const node = viewport.current;
    if (!node) return;
    const resize = new ResizeObserver(restore);
    resize.observe(node);
    document.addEventListener('visibilitychange', restore);
    window.addEventListener('focus', restore);
    return () => {
      resize.disconnect();
      document.removeEventListener('visibilitychange', restore);
      window.removeEventListener('focus', restore);
    };
  }, []);

  return (
    <div className="conversation-shell">
      <div
        ref={viewport}
        className="conversation"
        onScroll={(event) => {
          const node = event.currentTarget;
          if (!whenVisible(node)) return;
          const restored = restoredScrollTop.current === node.scrollTop;
          restoredScrollTop.current = undefined;
          if (restored) return;
          const follow = node.scrollHeight - node.scrollTop - node.clientHeight < 48;
          remember(node, follow);
          if (follow) onReadLatest();
        }}
      >
        <div className="timeline">
          {earlier !== 'none' && <p className="timeline-note">当前视图可能省略较早的记录。</p>}
          {items.map((item) => (
            <div key={item.itemId} data-timeline-item={item.itemId}>
              <TimelineItem agentName={agentName} item={item} onChangeSelect={onChangeSelect} />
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
