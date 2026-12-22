import { useEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import {
  AlertCircle,
  Braces,
  ClipboardList,
  PanelLeftOpen,
  RefreshCw,
  ScanSearch,
} from 'lucide-react';
import { errorMessage, sessionsApi } from '@omuvo/client';
import type { RuntimeStatus } from '@omuvo/protocol';
import { SignalArt } from '@omuvo/ui';
import { Composer } from './Composer';
import { Conversation } from './Conversation';
import { RequestCard } from './RequestCard';
import { Sidebar } from './Sidebar';
import { locale, translate } from './i18n';
import { useSession, useSessions } from './useSessions';
import './styles.css';

const suggestions = [
  [Braces, 'welcome.explain.label', 'welcome.explain.prompt'],
  [ClipboardList, 'welcome.plan.label', 'welcome.plan.prompt'],
  [ScanSearch, 'welcome.debug.label', 'welcome.debug.prompt'],
] as const;

function Welcome({ onSuggest }: { onSuggest: (prompt: string) => void }) {
  return (
    <section className="welcome" aria-label={translate('welcome.label')}>
      <SignalArt />
      <h2>{translate('welcome.title')}</h2>
      <p>{translate('welcome.description')}</p>
      <div className="suggestions">
        {suggestions.map(([Icon, label, prompt]) => (
          <button type="button" onClick={() => onSuggest(translate(prompt))} key={label}>
            <Icon size={15} />
            {translate(label)}
          </button>
        ))}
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
  const [status, setStatus] = useState<RuntimeStatus | null>(null);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [pending, setPending] = useState<Record<string, boolean>>({});
  const [focusVersion, setFocusVersion] = useState(0);
  const [statusRefresh, setStatusRefresh] = useState(0);
  const inflight = useRef(new Set<string>());
  const selected = useRef(currentId);
  const selectionVersion = useRef(0);
  const list = useSessions();
  const { state, connection, readError, refresh, reconnect } = useSession(
    currentId,
    list.putSession,
  );
  const key = currentId || '';
  const value = drafts[key] || '';
  const items = state?.items || [];
  const running = state?.running === true;
  const requests = state?.requests || [];
  const canMutate = Boolean(
    status?.available && (!currentId || (state && connection === 'connected')),
  );
  const empty = !currentId || (state && items.length === 0 && !running && requests.length === 0);
  const title =
    state?.session?.title ||
    list.sessions.find((session) => session.id === currentId)?.title ||
    translate('session.new');

  useEffect(() => {
    const controller = new AbortController();
    async function refresh() {
      try {
        setStatus(await sessionsApi.status(controller.signal));
      } catch (error) {
        if (!controller.signal.aborted) setStatus({ available: false, error: errorMessage(error) });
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

  function choose(id: string | null) {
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

  function changeDraft(text: string) {
    setDrafts((previous) => ({ ...previous, [key]: text }));
  }

  async function withPending(
    id: string,
    action: (claim: (alias: string) => void) => Promise<void>,
  ) {
    if (inflight.current.has(id)) return;
    inflight.current.add(id);
    setPending((previous) => ({ ...previous, [id]: true }));
    setErrors((previous) => ({ ...previous, [id]: '' }));
    const claimed = [id];
    function claim(alias: string) {
      claimed.push(alias);
      inflight.current.add(alias);
      setPending((previous) => ({ ...previous, [alias]: true }));
    }
    try {
      await action(claim);
    } catch (error) {
      setErrors((previous) => ({ ...previous, [id]: errorMessage(error) }));
      await refresh(id);
    } finally {
      for (const item of claimed) inflight.current.delete(item);
      setPending((previous) => ({
        ...previous,
        ...Object.fromEntries(claimed.map((item) => [item, false])),
      }));
    }
  }

  function send() {
    const input = value.trim();
    if (!input || running || !canMutate) return;
    const version = selectionVersion.current;
    void withPending(key, async (claim) => {
      let id = currentId;
      if (!id) {
        const created = await sessionsApi.create();
        const newId = created.id;
        id = newId;
        claim(newId);
        list.putSession(created);
        try {
          await sessionsApi.send(newId, input);
        } catch (error) {
          setDrafts((previous) => ({
            ...previous,
            [newId]: previous[newId] || value,
            '': previous[''] === value ? '' : previous[''] || '',
          }));
          setErrors((previous) => ({ ...previous, [newId]: errorMessage(error) }));
          if (selectionVersion.current === version) choose(newId);
          await refresh(newId);
          return;
        }
        if (selectionVersion.current === version) choose(id);
      } else {
        await sessionsApi.send(id, input);
      }
      setDrafts((previous) => (previous[key] === value ? { ...previous, [key]: '' } : previous));
      await refresh(id);
    });
  }

  const relay = (action: (id: string) => Promise<void>) => {
    if (currentId && canMutate)
      void withPending(key, async () => {
        await action(currentId);
        await refresh(currentId);
      });
  };
  const failure = errors[key] || readError || state?.error || status?.error;
  const unavailable = status?.available === false || Boolean(readError);
  const connecting = status === null || Boolean(currentId && connection !== 'connected');
  const runtimeState =
    status === null ? 'connecting' : status.available ? 'connected' : 'unavailable';
  const label =
    status?.available === false
      ? translate('status.runtimeUnavailable')
      : readError
        ? translate('status.sessionUnavailable')
        : connection === 'reconnecting'
          ? translate('status.reconnecting')
          : connecting
            ? translate('status.connecting')
            : translate('status.connected');
  const statusClass = unavailable ? 'failed' : connecting ? '' : 'online';
  const retryable =
    status?.available === false || Boolean(readError) || connection === 'reconnecting';

  return (
    <div className={`workspace ${open ? '' : 'sidebar-closed'}`}>
      <Sidebar
        sessions={list.sessions}
        currentId={currentId}
        open={open}
        setOpen={setOpen}
        onNew={() => {
          choose(null);
          setFocusVersion((number) => number + 1);
        }}
        onSelect={choose}
        listing={list.listing}
        listError={list.listError}
        cursor={list.cursor}
        onMore={list.loadPage}
      />
      {open && (
        <button
          type="button"
          className="sidebar-backdrop"
          aria-label="收起会话侧栏"
          onClick={() => setOpen(false)}
        />
      )}
      <main className="main-panel" inert={open && matchMedia('(max-width: 680px)').matches}>
        <header className="main-header">
          <div className="header-title">
            {!open && (
              <button
                type="button"
                className="icon-button"
                aria-label="展开侧栏"
                title="展开侧栏"
                onClick={() => setOpen(true)}
              >
                <PanelLeftOpen size={18} />
              </button>
            )}
            <h1 title={title}>{title}</h1>
          </div>
          <div className="header-status">
            <span
              role="status"
              data-runtime-state={runtimeState}
              className={`status-pill ${statusClass}`}
            >
              {label}
            </span>
            {retryable && (
              <button
                type="button"
                className="icon-button"
                title="重试连接"
                aria-label="重试连接"
                onClick={() => {
                  setStatusRefresh((count) => count + 1);
                  reconnect();
                }}
              >
                <RefreshCw size={15} />
              </button>
            )}
          </div>
        </header>
        <div className={`body-panel ${empty ? 'empty-body' : ''}`}>
          {empty ? (
            <Welcome
              onSuggest={(prompt) => {
                changeDraft(prompt);
                setFocusVersion((number) => number + 1);
              }}
            />
          ) : !state ? (
            <div className="loading-session" role="status">
              {readError ? '无法打开会话' : '正在读取会话…'}
            </div>
          ) : (
            <Conversation
              key={currentId}
              items={items}
              running={running && requests.length === 0}
              requestCount={requests.length}
            >
              {requests.map((prompt) => (
                <RequestCard
                  key={prompt.id}
                  request={prompt}
                  busy={Boolean(pending[key]) || !canMutate}
                  onRespond={(body) => relay((id) => sessionsApi.respond(id, body))}
                />
              ))}
            </Conversation>
          )}
          <div className="compose-area">
            {failure && (
              <div className="message-error" role="alert">
                <AlertCircle size={16} />
                <span>{failure}</span>
              </div>
            )}
            <Composer
              value={value}
              onChange={changeDraft}
              onSend={send}
              onStop={() => relay(sessionsApi.stop)}
              running={running}
              canSend={canMutate}
              busy={Boolean(pending[key])}
              focusVersion={focusVersion}
            />
            <p className="compose-hint">会话由本机 Codex 处理，模型请求使用你的 Codex 配置。</p>
          </div>
        </div>
      </main>
    </div>
  );
}

const root = document.getElementById('root');
if (!root) throw new Error('Missing workbench mount element');
document.documentElement.lang = locale;
createRoot(root).render(<App />);
