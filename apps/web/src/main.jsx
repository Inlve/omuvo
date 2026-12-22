import React, { useEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { AlertCircle, Braces, ClipboardList, PanelLeftOpen, RefreshCw, ScanSearch } from 'lucide-react';
import { request, sessionPath } from './api.js';
import { SignalArt } from './Brand.jsx';
import { Composer } from './Composer.jsx';
import { Conversation } from './Conversation.jsx';
import { RequestCard } from './RequestCard.jsx';
import { Sidebar } from './Sidebar.jsx';
import { useSession, useSessions } from './useSessions.js';
import './styles.css';

const suggestions = [
  [Braces, '解释代码', '请帮我解释这段代码的工作原理：\n'],
  [ClipboardList, '制定计划', '请为以下任务整理一份可执行的计划：\n'],
  [ScanSearch, '排查问题', '请帮我排查这个问题：\n'],
];

function Welcome({ onSuggest }) {
  return (
    <section className="welcome" aria-label="开始会话">
      <SignalArt />
      <h2>想从哪里开始？</h2>
      <p>问一个问题，或者把手头的任务交给 Codex。</p>
      <div className="suggestions">
        {suggestions.map(([Icon, label, prompt]) => <button type="button" onClick={() => onSuggest(prompt)} key={label}>
          <Icon size={15} />{label}
        </button>)}
      </div>
    </section>
  );
}

function sessionIdFromUrl() {
  return new URL(location.href).searchParams.get('session');
}

function App() {
  const [open, setOpen] = useState(() => !matchMedia('(max-width: 680px)').matches);
  const [currentId, setCurrentId] = useState(sessionIdFromUrl);
  const [status, setStatus] = useState(null);
  const [drafts, setDrafts] = useState({});
  const [errors, setErrors] = useState({});
  const [pending, setPending] = useState({});
  const [focusVersion, setFocusVersion] = useState(0);
  const [statusRefresh, setStatusRefresh] = useState(0);
  const inflight = useRef(new Set());
  const selected = useRef(currentId);
  const selectionVersion = useRef(0);
  const list = useSessions();
  const { state, connection, readError, refresh, reconnect } = useSession(currentId, list.putSession);
  const key = currentId || '';
  const value = drafts[key] || '';
  const items = state?.items || [];
  const running = state?.running === true;
  const requests = state?.requests || [];
  const canMutate = Boolean(status?.available && (!currentId || (state && connection === 'connected')));
  const empty = !currentId || (state && items.length === 0 && !running && requests.length === 0);
  const title = state?.session?.title || list.sessions.find(session => session.id === currentId)?.title || '新建会话';

  useEffect(() => {
    const controller = new AbortController();
    async function refresh() {
      try {
        setStatus(await request('/status', { signal: controller.signal }));
      } catch (error) {
        if (!controller.signal.aborted) setStatus({ available: false, error: error.message });
      }
    }
    void refresh();
    const onOnline = () => void refresh();
    const onPopState = () => {
      selectionVersion.current++;
      selected.current = sessionIdFromUrl();
      setCurrentId(selected.current);
    };
    window.addEventListener('online', onOnline);
    window.addEventListener('popstate', onPopState);
    return () => {
      controller.abort();
      window.removeEventListener('online', onOnline);
      window.removeEventListener('popstate', onPopState);
    };
  }, [statusRefresh]);

  function choose(id) {
    selectionVersion.current++;
    if (selected.current !== id) {
      const url = new URL(location.href);
      if (id) url.searchParams.set('session', id);
      else url.searchParams.delete('session');
      history.pushState(null, '', url);
      selected.current = id;
      setCurrentId(id);
    }
    if (matchMedia('(max-width: 680px)').matches) setOpen(false);
  }

  function changeDraft(text) {
    setDrafts(previous => ({ ...previous, [key]: text }));
  }

  async function withPending(id, action) {
    if (inflight.current.has(id)) return;
    inflight.current.add(id);
    setPending(previous => ({ ...previous, [id]: true }));
    setErrors(previous => ({ ...previous, [id]: '' }));
    const claimed = [id];
    function claim(alias) {
      claimed.push(alias);
      inflight.current.add(alias);
      setPending(previous => ({ ...previous, [alias]: true }));
    }
    try {
      await action(claim);
    } catch (error) {
      setErrors(previous => ({ ...previous, [id]: error.message }));
      await refresh(id);
    } finally {
      for (const item of claimed) inflight.current.delete(item);
      setPending(previous => ({ ...previous, ...Object.fromEntries(claimed.map(item => [item, false])) }));
    }
  }

  function send() {
    const input = value.trim();
    if (!input || running || !canMutate) return;
    const version = selectionVersion.current;
    let id = currentId;
    void withPending(key, async claim => {
      if (!id) {
        const created = await request('/sessions', { body: {} });
        id = created.id;
        claim(id);
        list.putSession(created);
        try {
          await request(sessionPath(id, '/send'), { body: { text: input } });
        } catch (error) {
          setDrafts(previous => ({ ...previous, [id]: previous[id] || value, '': previous[''] === value ? '' : previous[''] }));
          setErrors(previous => ({ ...previous, [id]: error.message }));
          if (selectionVersion.current === version) choose(id);
          await refresh(id);
          return;
        }
        if (selectionVersion.current === version) choose(id);
      } else {
        await request(sessionPath(id, '/send'), { body: { text: input } });
      }
      setDrafts(previous => previous[key] === value ? { ...previous, [key]: '' } : previous);
      await refresh(id);
    });
  }

  const relay = (action, body) => {
    if (currentId && canMutate) void withPending(key, async () => {
      await request(sessionPath(currentId, `/${action}`), { body });
      await refresh(currentId);
    });
  };
  const failure = errors[key] || readError || state?.error || status?.error;
  const unavailable = status?.available === false || Boolean(readError);
  const connecting = status === null || Boolean(currentId && connection !== 'connected');
  const label = status?.available === false ? '运行层不可用'
    : readError ? '会话不可用'
    : connection === 'reconnecting' ? '正在重连'
    : connecting ? '正在连接' : '运行层已连接';
  const statusClass = unavailable ? 'failed' : connecting ? '' : 'online';
  const retryable = status?.available === false || Boolean(readError) || connection === 'reconnecting';

  return (
    <div className={`workspace ${open ? '' : 'sidebar-closed'}`}>
      <Sidebar sessions={list.sessions} currentId={currentId} open={open} setOpen={setOpen}
        onNew={() => { choose(null); setFocusVersion(number => number + 1); }} onSelect={choose}
        listing={list.listing} listError={list.listError} cursor={list.cursor} onMore={list.loadPage} />
      {open && <button type="button" className="sidebar-backdrop" aria-label="收起会话侧栏" onClick={() => setOpen(false)} />}
      <main className="main-panel" inert={open && matchMedia('(max-width: 680px)').matches}>
        <header className="main-header">
          <div className="header-title">
            {!open && <button type="button" className="icon-button" aria-label="展开侧栏" title="展开侧栏" onClick={() => setOpen(true)}>
              <PanelLeftOpen size={18} />
            </button>}
            <h1 title={title}>{title}</h1>
          </div>
          <div className="header-status">
            <span role="status" className={`status-pill ${statusClass}`}>{label}</span>
            {retryable && <button type="button" className="icon-button" title="重试连接" aria-label="重试连接" onClick={() => {
              setStatusRefresh(count => count + 1);
              reconnect();
            }}><RefreshCw size={15} /></button>}
          </div>
        </header>
        <div className={`body-panel ${empty ? 'empty-body' : ''}`}>
          {empty ? <Welcome onSuggest={prompt => { changeDraft(prompt); setFocusVersion(number => number + 1); }} />
            : !state ? <div className="loading-session" role="status">{readError ? '无法打开会话' : '正在读取会话…'}</div>
            : <Conversation key={currentId} items={items} running={running && requests.length === 0} requestCount={requests.length}>
              {requests.map(prompt => <RequestCard key={prompt.id} request={prompt} busy={pending[key] || !canMutate} onRespond={body => relay('respond', body)} />)}
            </Conversation>}
          <div className="compose-area">
            {failure && <div className="message-error" role="alert"><AlertCircle size={16} /><span>{typeof failure === 'string' ? failure : failure.message || '操作失败'}</span></div>}
            <Composer value={value} onChange={changeDraft} onSend={send} onStop={() => relay('stop', {})}
              running={running} canSend={canMutate} busy={pending[key]} focusVersion={focusVersion} />
            <p className="compose-hint">会话由本机 Codex 处理，模型请求使用你的 Codex 配置。</p>
          </div>
        </div>
      </main>
    </div>
  );
}

createRoot(document.getElementById('root')).render(<App />);
