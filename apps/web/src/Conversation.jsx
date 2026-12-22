import React, { memo, useEffect, useRef, useState } from 'react';
import { Check, ChevronRight, Copy, ListChecks, Sparkles, Terminal } from 'lucide-react';
import Markdown from 'react-markdown';
import rehypeHighlight from 'rehype-highlight';
import remarkGfm from 'remark-gfm';
import 'highlight.js/styles/github.css';

function CodeBlock({ children }) {
  const pre = useRef(null);
  const [copyStatus, setCopyStatus] = useState('');
  const language = children?.props?.className?.match(/(?:^| )language-(\S+)/)?.[1];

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

const components = {
  pre: CodeBlock,
  a: ({ children }) => <span className="markdown-link">{children}</span>,
  img: ({ alt }) => <span className="markdown-image">{alt ? `[图片：${alt}]` : '[图片]'}</span>,
  table: ({ children }) => <div className="table-scroll"><table>{children}</table></div>,
};

const RenderMarkdown = memo(function RenderMarkdown({ text }) {
  return (
    <div className="markdown">
      <Markdown skipHtml remarkPlugins={[remarkGfm]} rehypePlugins={[rehypeHighlight]} components={components}>
        {text}
      </Markdown>
    </div>
  );
});

const activity = {
  reasoning: ['推理摘要', Sparkles],
  plan: ['执行计划', ListChecks],
  tool: ['工具调用', Terminal],
};

function TimelineItem({ item }) {
  if (item.kind === 'user') {
    return <article aria-label="你" className="user-message">{item.text}</article>;
  }
  if (item.kind === 'assistant') {
    return (
      <article aria-label="Codex" className="assistant-message">
        <div className="assistant-label"><Sparkles size={15} /> Codex</div>
        <RenderMarkdown text={item.text} />
      </article>
    );
  }

  const [label, Icon] = activity[item.kind] || ['事件', Terminal];
  return (
    <details className="activity">
      <summary><ChevronRight size={14} /><Icon size={15} /><span>{item.title || label}</span><small>{item.status === 'inProgress' ? '进行中' : item.status === 'failed' ? '失败' : ''}</small></summary>
      {item.kind === 'plan' || item.kind === 'reasoning'
        ? <RenderMarkdown text={item.text || ''} />
        : <pre>{item.text || '暂无输出'}</pre>}
    </details>
  );
}

export function Conversation({ items, running, requestCount, children }) {
  const viewport = useRef(null);
  const pinned = useRef(true);

  useEffect(() => {
    if (pinned.current) {
      viewport.current.scrollTop = viewport.current.scrollHeight;
    }
  }, [items, running, requestCount]);

  return (
    <div ref={viewport} className="conversation" onScroll={() => {
      const { scrollHeight, scrollTop, clientHeight } = viewport.current;
      pinned.current = scrollHeight - scrollTop - clientHeight < 96;
    }}>
      <div className="timeline">
        {items.map(item => <TimelineItem key={item.id} item={item} />)}
        {children}
        {running && <div className="thinking" role="status"><span /> Codex 正在处理</div>}
      </div>
    </div>
  );
}
