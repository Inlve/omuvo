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
import { RequestError, RuntimeClient } from '@omuvo/client';
import type {
  Capability,
  ErrorReason,
  InteractionResponse,
  OperationReceipt,
} from '@omuvo/protocol/v1';
import { SignalArt } from '@omuvo/ui';
import { Composer } from './Composer';
import { Conversation } from './Conversation';
import { RequestCard } from './RequestCard';
import { Sidebar } from './Sidebar';
import { locale, translate } from './i18n';
import { useRuntime, useSession, useSessions, waitForSnapshot } from './useSessions';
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

type Confirmed = (receipt: OperationReceipt) => void;

type Recovery = {
  operationId: string;
  confirm: Confirmed;
  checked?: boolean;
  released?: boolean;
};

type Notice = {
  text: string;
  recovery?: Recovery;
};

const conflictMessages: Partial<Record<ErrorReason, string>> = {
  stale_revision: '会话已在另一端更新。请核对最新状态后再发送，草稿已保留。',
  session_busy: '会话正在执行任务。任务结束后可以继续发送，草稿已保留。',
  native_session_occupied: '会话正在被其他 Codex 客户端使用，草稿已保留。',
  stale_turn: '当前轮次已经变化。',
  interaction_closed: '这项交互已经处理。',
  interaction_expired: '这项交互已过期。',
};

function describeError(error: unknown) {
  if (error instanceof RequestError && error.reason) {
    return conflictMessages[error.reason] ?? error.message;
  }
  return error instanceof Error ? error.message : '操作失败';
}

function App() {
  const [client] = useState(() => new RuntimeClient());
  const [open, setOpen] = useState(() => !matchMedia('(max-width: 680px)').matches);
  const [currentId, setCurrentId] = useState(sessionIdFromUrl);
  const [drafts, setDrafts] = useState(new Map<string, string>());
  const [notices, setNotices] = useState(new Map<string, Notice>());
  const [pending, setPending] = useState(new Set<string>());
  const [sent, setSent] = useState(new Map<string, { turnId: string; text: string }>());
  const [focusVersion, setFocusVersion] = useState(0);
  const inflight = useRef(new Set<string>());
  const selected = useRef(currentId);
  const selectionVersion = useRef(0);

  const connection = useRuntime(client);
  const connected = connection.status === 'ready';
  const can = (method: Capability) => connected && connection.capabilities.includes(method);
  const list = useSessions(client, can('Session.list'));
  const { view, retry } = useSession(client, currentId, list.putSession);
  const snapshot = view?.snapshot;
  const key = currentId ?? '';
  const value = drafts.get(key) ?? '';
  const notice = notices.get(key);
  const items = snapshot?.timeline.items ?? [];
  const requests = snapshot?.interactions ?? [];
  const turn = snapshot?.turn;
  const running =
    turn?.status === 'starting' || turn?.status === 'running' || turn?.status === 'stopping';
  const ready = connected && view?.status === 'ready' && Boolean(snapshot);
  const recovery = notice?.recovery;
  const locked = Boolean(recovery && !recovery.released);
  const mayRelease = Boolean(
    recovery?.checked &&
    locked &&
    connected &&
    (!currentId || (ready && turn?.status !== 'unknown')),
  );
  const maySend =
    !locked &&
    can('Turn.start') &&
    (currentId ? ready && turn?.status !== 'unknown' : can('Session.create'));
  const mayStop = !locked && ready && can('Turn.stop') && turn?.status !== 'stopping';
  const mayRespond = !locked && ready && can('Interaction.respond');
  const empty = !currentId || (snapshot && items.length === 0 && !running && requests.length === 0);
  const title =
    snapshot?.session.title ||
    list.sessions.find((session) => session.sessionId === currentId)?.title ||
    translate('session.new');

  useEffect(() => {
    const onPopState = () => {
      selectionVersion.current++;
      selected.current = sessionIdFromUrl();
      setCurrentId(selected.current);
    };
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, []);

  useEffect(() => {
    if (!currentId || !turn) return;
    const previous = sent.get(currentId);
    if (!previous || previous.turnId !== turn.turnId) return;
    if (turn.status !== 'completed' && turn.status !== 'stopped' && turn.status !== 'failed')
      return;
    let active = true;
    queueMicrotask(() => {
      if (!active) return;
      if (turn.status === 'failed') {
        setDrafts((current) =>
          current.get(currentId) ? current : new Map(current).set(currentId, previous.text),
        );
      }
      setSent((current) => {
        const remaining = new Map(current);
        remaining.delete(currentId);
        return remaining;
      });
    });
    return () => {
      active = false;
    };
  }, [currentId, sent, turn]);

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
    setDrafts((previous) => new Map(previous).set(key, text));
  }

  function setNotice(id: string, next?: Notice) {
    setNotices((previous) => {
      const updated = new Map(previous);
      if (next) updated.set(id, next);
      else updated.delete(id);
      return updated;
    });
  }

  async function withPending(
    id: string,
    action: (retarget: (id: string) => void) => Promise<void>,
  ) {
    if (inflight.current.has(id)) return;
    let errorTarget = id;
    const claimed = new Set<string>();
    const retarget = (target: string) => {
      errorTarget = target;
      claimed.add(target);
      inflight.current.add(target);
      setPending((previous) => new Set(previous).add(target));
    };
    retarget(id);
    try {
      await action(retarget);
    } catch (error) {
      setNotice(errorTarget, { text: describeError(error) });
    } finally {
      for (const item of claimed) inflight.current.delete(item);
      setPending((previous) => new Set([...previous].filter((item) => !claimed.has(item))));
    }
  }

  function applyReceipt(
    id: string,
    receipt: OperationReceipt,
    confirm: Confirmed,
    previousRecovery?: Recovery,
  ) {
    if (receipt.status === 'succeeded') {
      confirm(receipt);
      setNotice(id);
      return true;
    }
    if (receipt.status === 'failed') {
      const reason = receipt.error?.details?.reason;
      setNotice(id, {
        text:
          (reason && conflictMessages[reason]) ||
          receipt.error?.message ||
          '操作执行失败，草稿已保留。',
      });
    } else {
      setNotice(id, {
        text:
          receipt.status === 'outcomeUnknown'
            ? '执行结果未确认，草稿已保留。'
            : '操作仍在处理，等待结果确认。',
        recovery: {
          operationId: receipt.operationId,
          confirm,
          checked: Boolean(previousRecovery && receipt.status === 'outcomeUnknown'),
          released: previousRecovery?.released && receipt.status === 'outcomeUnknown',
        },
      });
    }
    return false;
  }

  async function write(id: string, request: () => Promise<OperationReceipt>, confirm: Confirmed) {
    setNotice(id);
    try {
      return applyReceipt(id, await request(), confirm);
    } catch (error) {
      if (error instanceof RequestError && error.operationId && error.code === 'outcome_unknown') {
        setNotice(id, {
          text: '执行结果未确认，草稿已保留。',
          recovery: { operationId: error.operationId, confirm },
        });
        return false;
      }
      throw error;
    }
  }

  function recover() {
    if (!recovery || !can('Operation.get')) return;
    void withPending(key, async () => {
      try {
        applyReceipt(
          key,
          await client.getOperation(recovery.operationId),
          recovery.confirm,
          recovery,
        );
      } catch (error) {
        const missing =
          error instanceof RequestError && ['not_found', 'operation_expired'].includes(error.code);
        setNotice(key, {
          text: missing
            ? '无法查询原操作的结果，草稿已保留。请核对当前会话。'
            : describeError(error),
          recovery: { ...recovery, checked: recovery.checked || missing },
        });
      }
    });
  }

  function send() {
    if (!value.trim() || running || !maySend) return;
    const version = selectionVersion.current;
    void withPending(key, async (retarget) => {
      let id = currentId;
      let revision = snapshot?.revision;
      if (!id) {
        let createdId: string | undefined;
        const created = await write(
          key,
          () => client.create({}),
          (receipt) => {
            const target = receipt.details?.sessionId;
            if (!target) throw new Error('运行层未返回新会话 ID，草稿已保留。');
            createdId = target;
            setDrafts((previous) => {
              const moved = new Map(previous);
              if (!moved.has(target)) moved.set(target, value);
              if (moved.get('') === value) moved.delete('');
              return moved;
            });
            void list.loadPage(null);
            if (selectionVersion.current === version) choose(target);
          },
        );
        if (!created || !createdId) return;
        id = createdId;
        retarget(id);
        revision = (await waitForSnapshot(client, id)).revision;
      }
      if (!revision) throw new Error('等待会话同步后再发送，草稿已保留。');
      const sessionId = id;
      const expectedRevision = revision;
      await write(
        sessionId,
        () => client.startTurn({ sessionId, expectedRevision, text: value }),
        (receipt) => {
          const turnId = receipt.details?.turnId;
          if (turnId)
            setSent((current) => new Map(current).set(sessionId, { turnId, text: value }));
          setDrafts((previous) => {
            if (previous.get(sessionId) !== value) return previous;
            const remaining = new Map(previous);
            remaining.delete(sessionId);
            return remaining;
          });
        },
      );
    });
  }

  function relay(action: () => Promise<OperationReceipt>) {
    if (currentId)
      void withPending(currentId, async () => {
        await write(currentId, action, () => {});
      });
  }

  const readError = view?.error?.message;
  const failure =
    notice?.text ||
    readError ||
    connection.error?.message ||
    (turn?.status === 'failed' ? '任务执行失败。' : '');
  const connecting =
    connection.status === 'connecting' || (currentId && view?.status === 'loading');
  const reconnecting = view?.status === 'reconnecting' || connection.status === 'disconnected';
  const unavailable = connection.status === 'closed' || view?.status === 'error';
  const runtimeState = connected ? 'connected' : connecting ? 'connecting' : 'unavailable';
  const label = unavailable
    ? translate(
        view?.status === 'error' ? 'status.sessionUnavailable' : 'status.runtimeUnavailable',
      )
    : reconnecting
      ? translate('status.reconnecting')
      : connecting
        ? translate('status.connecting')
        : connected && !can('Turn.start')
          ? '只读模式'
          : turn?.status === 'unknown'
            ? '执行状态未确认'
            : turn?.status === 'stopping'
              ? '正在停止'
              : translate('status.connected');
  const statusClass = unavailable ? 'failed' : connecting || reconnecting ? '' : 'online';
  const retryable = unavailable || reconnecting;

  return (
    <div className={open ? 'workspace' : 'workspace sidebar-closed'}>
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
              className={['status-pill', statusClass].join(' ')}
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
                  if (view?.status === 'error') retry();
                  client.connect();
                }}
              >
                <RefreshCw size={15} />
              </button>
            )}
          </div>
        </header>
        <div className={empty ? 'body-panel empty-body' : 'body-panel'}>
          {empty ? (
            <Welcome
              onSuggest={(prompt) => {
                changeDraft(prompt);
                setFocusVersion((number) => number + 1);
              }}
            />
          ) : !snapshot ? (
            <div className="loading-session" role="status">
              {readError ? '无法打开会话' : '正在读取会话…'}
            </div>
          ) : (
            <Conversation
              key={currentId}
              items={items}
              earlier={snapshot.timeline.earlier}
              running={running && requests.length === 0}
              requestCount={requests.length}
            >
              {requests.map((prompt) => (
                <RequestCard
                  key={prompt.interactionId}
                  request={prompt}
                  busy={pending.has(key) || !mayRespond}
                  onRespond={(response: InteractionResponse) => {
                    if (mayRespond && currentId) {
                      relay(() =>
                        client.respond({
                          sessionId: currentId,
                          turnId: prompt.turnId,
                          interactionId: prompt.interactionId,
                          response,
                        }),
                      );
                    }
                  }}
                />
              ))}
            </Conversation>
          )}
          <div className="compose-area">
            {failure && (
              <div className="message-error" role="alert">
                <AlertCircle size={16} />
                <div>
                  <div>{failure}</div>
                  {recovery && (
                    <>
                      <small>操作 ID {recovery.operationId}</small>
                      <div className="message-error-actions">
                        <button
                          type="button"
                          disabled={!can('Operation.get') || pending.has(key)}
                          onClick={recover}
                        >
                          查询操作
                        </button>
                        {mayRelease && (
                          <button
                            type="button"
                            disabled={pending.has(key)}
                            onClick={() =>
                              setNotice(key, {
                                text: '原操作结果仍未确认。草稿已保留，继续操作需要重新提交。',
                                recovery: { ...recovery, released: true },
                              })
                            }
                          >
                            已核对，解除界面限制
                          </button>
                        )}
                      </div>
                    </>
                  )}
                </div>
              </div>
            )}
            <Composer
              value={value}
              onChange={changeDraft}
              onSend={send}
              onStop={() => {
                if (mayStop && currentId && turn) {
                  relay(() => client.stopTurn({ sessionId: currentId, turnId: turn.turnId }));
                }
              }}
              running={running}
              canSend={maySend}
              canStop={mayStop}
              busy={pending.has(key)}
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
