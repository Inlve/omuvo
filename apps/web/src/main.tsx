import { useCallback, useEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import {
  AlertCircle,
  Braces,
  ClipboardList,
  GitCompare,
  PanelLeftOpen,
  ScanSearch,
} from 'lucide-react';
import { RequestError, RuntimeClient } from '@omuvo/client';
import { createPlatformActions } from '@omuvo/platform';
import type {
  AgentProfile,
  ErrorReason,
  InteractionResponse,
  OperationReceipt,
  TimelineItem,
} from '@omuvo/protocol/v1';
import { SignalArt } from '@omuvo/ui';
import { Composer } from './Composer';
import { CodeActionProvider } from './CodeBlockActions';
import { Conversation, type ReadingPositions } from './Conversation';
import { quoteMessage } from './conversationReading';
import { ChangesPanel } from './ChangesPanel';
import { MemoryDialog } from './MemoryDialog';
import { RequestCard } from './RequestCard';
import { Sidebar } from './Sidebar';
import { Workbench, useNarrowWorkbench } from './Workbench';
import { describeAgent } from './agent';
import { locale, translate } from './i18n';
import { useOrganization } from './organization';
import { hasAgentCapability, hasRuntimeCapability, sessionActions } from './sessionActions';
import { useConversationHistory } from './useConversationHistory';
import {
  useRuntime,
  useSession,
  useSessionActivity,
  useSessions,
  waitForSnapshot,
} from './useSessions';
import { workbenchLabels as labels } from './workbenchLabels';
import './styles.css';

const suggestions = [
  [Braces, 'welcome.explain.label', 'welcome.explain.prompt'],
  [ClipboardList, 'welcome.plan.label', 'welcome.plan.prompt'],
  [ScanSearch, 'welcome.debug.label', 'welcome.debug.prompt'],
] as const;

function Welcome({
  onSuggest,
  localModelFixture,
}: {
  onSuggest: (prompt: string) => void;
  localModelFixture: boolean;
}) {
  return (
    <section className="welcome" aria-label={translate('welcome.label')}>
      <SignalArt />
      <h2>{translate('welcome.title')}</h2>
      <p>{localModelFixture ? labels.localModelWelcome : translate('welcome.description')}</p>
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

const noItems: TimelineItem[] = [];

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
  agent_unavailable: labels.agentUnavailable,
  agent_capability_unavailable: labels.agentUnavailable,
  stale_revision: '会话已在另一端更新。请核对最新状态后再发送，草稿已保留。',
  session_busy: '会话正在执行任务。任务结束后可以继续发送，草稿已保留。',
  native_session_occupied: '会话正在被其他客户端使用，草稿已保留。',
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

function App({ localModelFixture }: { localModelFixture: boolean }) {
  const [client] = useState(() => new RuntimeClient());
  const [open, setOpen] = useState(() => !matchMedia('(max-width: 680px)').matches);
  const [currentId, setCurrentId] = useState(sessionIdFromUrl);
  const narrow = useNarrowWorkbench(setOpen);
  const organization = useOrganization(currentId);
  const [selectedChange, selectChange] = useState<{ sessionId: string | null; itemId: string }>();
  const [drafts, setDrafts] = useState(new Map<string, string>());
  const [draftProfiles, setDraftProfiles] = useState(new Map<string, Readonly<AgentProfile>>());
  const [notices, setNotices] = useState(new Map<string, Notice>());
  const [pending, setPending] = useState(new Set<string>());
  const [sent, setSent] = useState(new Map<string, { turnId: string; text: string }>());
  const [focusVersion, setFocusVersion] = useState(0);
  const inflight = useRef(new Set<string>());
  const selected = useRef(currentId);
  const selectionVersion = useRef(0);

  const connection = useRuntime(client);
  const { badges, markRead } = useSessionActivity(client);
  const [readingPositions] = useState<ReadingPositions>(() => new Map());
  const connected = connection.status === 'ready';
  const canList = hasRuntimeCapability(connection, 'Session.list');
  const list = useSessions(client, canList);
  const { view, retry } = useSession(client, currentId, list.putSession);
  const snapshot = view?.snapshot;
  const key = currentId ?? organization.draftKey;
  const value = drafts.get(key) ?? '';
  const notice = notices.get(key);
  const items = snapshot?.timeline.items ?? noItems;
  const historyView = useConversationHistory(
    client,
    currentId,
    items,
    snapshot?.timeline.earlier ?? 'unknown',
    view?.status === 'ready' &&
      hasAgentCapability(connection, snapshot?.session, 'Session.history'),
  );
  const changes = historyView.items.filter(
    (item): item is Extract<TimelineItem, { kind: 'diff' }> => item.kind === 'diff',
  );
  const activeChange = selectedChange?.sessionId === currentId ? selectedChange.itemId : '';
  const requests = snapshot?.interactions ?? [];
  const turn = snapshot?.turn;
  const observedTurnId = turn?.turnId;
  const observedStatus = turn?.status;
  const currentActivity = connection.activity?.find(({ sessionId }) => sessionId === currentId);
  const hasUnread = currentId && badges.get(currentId)?.unread;
  const markLatestRead = useCallback(() => {
    if (
      hasUnread &&
      currentId &&
      observedTurnId &&
      observedStatus &&
      currentActivity?.turnId === observedTurnId &&
      currentActivity.status === observedStatus &&
      view?.status === 'ready'
    ) {
      markRead(currentId, observedTurnId, observedStatus);
    }
  }, [
    currentActivity,
    currentId,
    hasUnread,
    markRead,
    observedStatus,
    observedTurnId,
    view?.status,
  ]);
  const recovery = notice?.recovery;
  const locked = Boolean(recovery && !recovery.released);
  const currentSession =
    snapshot?.session ?? list.sessions.find((session) => session.sessionId === currentId);
  const profiles = connected
    ? (connection.profileStatus ?? connection.profiles ?? legacyProfiles)
    : [];
  const visibleProfiles = localModelFixture
    ? profiles.filter(({ profileId }) => profileId === 'codex')
    : profiles;
  const canCreateConversation = (profile: AgentProfile) =>
    hasAgentCapability(connection, profile, 'Session.create') &&
    hasAgentCapability(connection, profile, 'Session.subscribe') &&
    hasAgentCapability(connection, profile, 'Turn.start');
  const availableProfiles = visibleProfiles.filter(canCreateConversation);
  const pinnedProfile = draftProfiles.get(organization.draftKey);
  const draftProfile = pinnedProfile ?? availableProfiles[0] ?? visibleProfiles[0];
  const agentAvailable = draftProfile
    ? availableProfiles.some(
        ({ profileId, agentKind }) =>
          profileId === draftProfile.profileId && agentKind === draftProfile.agentKind,
      )
    : false;
  const selectedProfile = currentId ? currentSession : draftProfile;
  const selectedStatus = connection.profileStatus?.find(
    ({ profileId, agentKind }) =>
      profileId === selectedProfile?.profileId && agentKind === selectedProfile?.agentKind,
  );
  const selectedAgentUnavailable =
    connected &&
    (selectedStatus?.available === false ||
      (!currentId && hasRuntimeCapability(connection, 'Session.create') && !agentAvailable));
  const unavailableHistory =
    connection.profileStatus
      ?.filter(({ historyUnavailable }) => historyUnavailable)
      .map(({ label }) => label) ?? [];
  const { running, maySend, mayStop, mayRespond, mayRelease, mayQueryReceipt, readOnly } =
    sessionActions({
      connection,
      agent: selectedProfile,
      view,
      existingSession: currentId !== null,
      locked,
      receiptChecked: Boolean(recovery?.checked),
    });
  const empty = !currentId || (snapshot && items.length === 0 && !running && requests.length === 0);
  const agentName = currentId
    ? describeAgent(currentSession, localModelFixture)
    : localModelFixture
      ? describeAgent(draftProfile, true)
      : (draftProfile?.label ?? labels.agent);
  const title = currentSession?.title || translate('session.new');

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
    if (narrow) setOpen(false);
  }

  function changeDraft(text: string) {
    setDrafts((previous) => new Map(previous).set(key, text));
    if (!currentId && text.trim() && draftProfile && !pinnedProfile) {
      setDraftProfiles((previous) => new Map(previous).set(organization.draftKey, draftProfile));
    }
  }

  const quoteIntoDraft = useCallback(
    (message: string) => {
      setDrafts((previous) =>
        new Map(previous).set(key, quoteMessage(previous.get(key) ?? '', message)),
      );
      setFocusVersion((number) => number + 1);
    },
    [key],
  );

  const showChange = useCallback(
    (itemId: string) => selectChange({ sessionId: currentId, itemId }),
    [currentId],
  );

  function selectAgent(id: string) {
    const profile = availableProfiles.find(({ profileId }) => profileId === id);
    if (!currentId && !inflight.current.has(key) && profile && !locked) {
      setDraftProfiles((previous) => new Map(previous).set(organization.draftKey, profile));
    }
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
    if (!recovery || !mayQueryReceipt) return;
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
    if (!value.trim() || running || !maySend || inflight.current.has(key)) return;
    if (!currentId && (!draftProfile || !agentAvailable)) return;
    const version = selectionVersion.current;
    const attachment = organization.attachment;
    const profileId = draftProfile?.profileId;
    if (!currentId && draftProfile && !pinnedProfile) {
      setDraftProfiles((previous) => new Map(previous).set(organization.draftKey, draftProfile));
    }
    void withPending(key, async (retarget) => {
      let id = currentId;
      let revision = snapshot?.revision;
      if (!id) {
        let createdId: string | undefined;
        const created = await write(
          key,
          () =>
            client.create({
              ...(organization.projectName ? { workspaceId: 'local' } : {}),
              ...(profileId ? { profileId } : {}),
            }),
          (receipt) => {
            const target = receipt.details?.sessionId;
            if (!target) throw new Error('运行层未返回新会话 ID，草稿已保留。');
            createdId = target;
            const stillSelected = selectionVersion.current === version;
            organization.created(target, stillSelected);
            setDrafts((previous) => {
              const moved = new Map(previous);
              if (!moved.has(target)) moved.set(target, value);
              if (moved.get(key) === value) moved.delete(key);
              return moved;
            });
            void list.loadPage(null);
            if (stillSelected) choose(target);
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
      const submittedAttachment =
        attachment?.workspaceId === organization.workspaceForSend(sessionId)
          ? attachment
          : undefined;
      const text = submittedAttachment ? value + '\n\n' + submittedAttachment.text : value;
      await write(
        sessionId,
        () => client.startTurn({ sessionId, expectedRevision, text }),
        (receipt) => {
          if (submittedAttachment) organization.clearAttachment(submittedAttachment);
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
        : readOnly
          ? '只读模式'
          : turn?.status === 'unknown'
            ? '执行状态未确认'
            : turn?.status === 'stopping'
              ? '正在停止'
              : translate('status.connected');
  const statusClass = unavailable ? 'failed' : connecting || reconnecting ? '' : 'online';
  const retryable = unavailable || reconnecting;

  return (
    <Workbench
      agentName={agentName}
      open={open}
      setOpen={setOpen}
      narrow={narrow}
      onMemory={organization.openMemory}
      label={label}
      statusClass={statusClass}
      runtimeState={runtimeState}
      onRetry={
        retryable
          ? () => {
              if (view?.status === 'error') retry();
              client.connect();
            }
          : undefined
      }
      sidebar={
        <Sidebar
          localModelFixture={localModelFixture}
          sessions={list.sessions}
          badges={badges}
          currentId={currentId}
          open={open}
          setOpen={setOpen}
          onNew={() => {
            choose(null);
            setFocusVersion((number) => number + 1);
          }}
          onSelect={choose}
          listing={list.listing}
          canList={canList}
          listError={list.listError}
          unavailableHistory={unavailableHistory}
          cursor={list.cursor}
          onMore={list.loadPage}
          organization={organization}
        />
      }
    >
      <main className="main-panel">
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
            {organization.path && (
              <span className="header-breadcrumb" title={organization.path}>
                {organization.path} /
              </span>
            )}
            <h1 title={title}>{title}</h1>
          </div>
          <div className="header-status">
            {changes.length > 0 && (
              <button
                type="button"
                className="workbench-button"
                aria-controls="session-changes"
                aria-expanded={Boolean(activeChange)}
                onClick={() => {
                  selectChange(
                    activeChange ? undefined : { sessionId: currentId, itemId: changes[0].itemId },
                  );
                }}
              >
                <GitCompare size={15} /> {labels.changes} <span>{changes.length}</span>
              </button>
            )}
          </div>
        </header>
        <div className="conversation-region">
          <div className={empty ? 'body-panel empty-body' : 'body-panel'}>
            {empty ? (
              <Welcome
                localModelFixture={localModelFixture}
                onSuggest={(prompt) => {
                  changeDraft(prompt);
                  setFocusVersion((number) => number + 1);
                }}
              />
            ) : !snapshot || !currentId ? (
              <div className="loading-session" role="status">
                {readError ? '无法打开会话' : '正在读取会话…'}
              </div>
            ) : (
              <Conversation
                key={currentId}
                sessionId={currentId}
                readingPositions={readingPositions}
                onReadLatest={markLatestRead}
                agentName={agentName}
                items={historyView.items}
                liveItems={items}
                history={historyView.status}
                running={running && requests.length === 0}
                requestCount={requests.length}
                onChangeSelect={showChange}
                onQuote={quoteIntoDraft}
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
                            disabled={!mayQueryReceipt || pending.has(key)}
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
                agentName={agentName}
                agentSelection={
                  !currentId &&
                  !localModelFixture &&
                  draftProfile &&
                  (visibleProfiles.length > 1 || (connected && !agentAvailable))
                    ? {
                        selectedId: draftProfile.profileId,
                        options: visibleProfiles.map((profile) => ({
                          ...profile,
                          disabled: !canCreateConversation(profile),
                        })),
                        disabled: pending.has(key) || locked || availableProfiles.length === 0,
                        onSelect: selectAgent,
                      }
                    : undefined
                }
                value={value}
                onChange={changeDraft}
                onSend={send}
                onStop={() => {
                  if (mayStop && currentId && turn) {
                    relay(() => client.stopTurn({ sessionId: currentId, turnId: turn.turnId }));
                  }
                }}
                running={running}
                canSend={maySend && (currentId !== null || agentAvailable)}
                canStop={mayStop}
                busy={pending.has(key)}
                focusVersion={focusVersion}
                projectName={organization.projectName}
                onMemory={organization.openMemory}
                memoryAttached={Boolean(organization.attachment)}
              />
              {selectedAgentUnavailable && (
                <p className="compose-hint">{labels.agentUnavailable}</p>
              )}
              {localModelFixture && <p className="compose-hint">{labels.localModel}</p>}
            </div>
          </div>
          {changes.length > 0 && activeChange && (
            <ChangesPanel
              entries={changes}
              selectedId={activeChange}
              onSelect={(itemId) => selectChange({ sessionId: currentId, itemId })}
              onClose={() => selectChange(undefined)}
            />
          )}
        </div>
      </main>
      <MemoryDialog organization={organization} />
    </Workbench>
  );
}

const legacyProfiles = [{ agentKind: 'codex', profileId: 'codex', label: 'Codex' }] as const;
const localModelFixture = import.meta.env.VITE_OMUVO_DEV_AGENT === 'ollama';
const platformActions = createPlatformActions();
const root = document.getElementById('root');
if (!root) throw new Error('Missing workbench mount element');
document.documentElement.lang = locale;
createRoot(root).render(
  <CodeActionProvider actions={platformActions}>
    <App localModelFixture={localModelFixture} />
  </CodeActionProvider>,
);
