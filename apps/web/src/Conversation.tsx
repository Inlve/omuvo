import { isValidElement, memo, type ReactNode, useEffect, useRef, useState } from 'react';
import {
  Check,
  ChevronRight,
  Copy,
  ListChecks,
  type LucideIcon,
  Sparkles,
  Terminal,
} from 'lucide-react';
import Markdown, { type Components } from 'react-markdown';
import rehypeHighlight from 'rehype-highlight';
import remarkGfm from 'remark-gfm';
import 'highlight.js/styles/github.css';
import type { Earlier, TimelineItem as TimelineEntry } from '@omuvo/protocol/v1';
import { agentName } from './agent';
import { workbenchLabels as labels } from './workbenchLabels';

function CodeBlock({ children }: { children?: ReactNode }) {
  const pre = useRef<HTMLPreElement>(null);
  const [copyStatus, setCopyStatus] = useState('');
  const className: unknown = isValidElement<{ className?: unknown }>(children)
    ? children.props.className
    : undefined;
  const language =
    typeof className === 'string' ? className.match(/(?:^| )language-(\S+)/)?.[1] : undefined;

  async function copy() {
    try {
      await navigator.clipboard.writeText(pre.current?.textContent || '');
      setCopyStatus('已复制');
    } catch {
      setCopyStatus('复制失败');
    }
  }

  return (
    <div className="code-block">
      <div className="code-tools">
        <span>{language || '代码'}</span>
        <button type="button" onClick={copy}>
          {copyStatus === '已复制' ? <Check size={14} /> : <Copy size={14} />}
          {copyStatus || '复制'}
        </button>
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
  item,
  onChangeSelect,
}: {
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

export function Conversation({
  items,
  earlier,
  running,
  requestCount,
  onChangeSelect,
  children,
}: {
  items: TimelineEntry[];
  earlier: Earlier;
  running: boolean;
  requestCount: number;
  onChangeSelect: (itemId: string) => void;
  children?: ReactNode;
}) {
  const viewport = useRef<HTMLDivElement>(null);
  const pinned = useRef(true);

  useEffect(() => {
    if (pinned.current && viewport.current) {
      viewport.current.scrollTop = viewport.current.scrollHeight;
    }
  }, [items, running, requestCount]);

  return (
    <div
      ref={viewport}
      className="conversation"
      onScroll={(event) => {
        const { scrollHeight, scrollTop, clientHeight } = event.currentTarget;
        pinned.current = scrollHeight - scrollTop - clientHeight < 96;
      }}
    >
      <div className="timeline">
        {earlier !== 'none' && <p className="timeline-note">当前视图可能省略较早的记录。</p>}
        {items.map((item) => (
          <TimelineItem key={item.itemId} item={item} onChangeSelect={onChangeSelect} />
        ))}
        {children}
        {running && (
          <div className="thinking" role="status">
            <span /> {agentName} 正在处理
          </div>
        )}
      </div>
    </div>
  );
}
