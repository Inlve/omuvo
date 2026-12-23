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
import { RequestError, RuntimeClient, type TurnContinueAfterUnknownParams } from '@omuvo/client';
import { createPlatformActions } from '@omuvo/platform';
import type {
  AgentProfile,
  ErrorReason,
  InteractionResponse,
  OperationReceipt,
  TimelineItem,
  SavedPosition,
  WorkbenchState,
} from '@omuvo/protocol/v1';
import { SignalArt } from '@omuvo/ui';
import { Composer } from './Composer';
import { AgentControls } from './AgentControls';
import { resolveModelSelection, sessionModel, type ModelSelection } from './modelSelection';
import { useAgentInspection } from './useAgentInspection';
import {
  appendAttachments,
  emptyAttachments,
  preparePrompt,
  readAttachments,
  restoreFailedInput,
  validPrompt,
  type DraftInput,
  type ImageAttachment,
  type SendShortcut,
} from './composerDraft';
import { normalizeImage } from './composerImage';
import { CodeActionProvider } from './CodeBlockActions';
import { Conversation } from './Conversation';
import { finishedWithoutReply, quoteMessage } from './conversationReading';
import { ChangesPanel } from './ChangesPanel';
import { MemoryDialog } from './MemoryDialog';
import { RequestCard } from './RequestCard';
import { Sidebar } from './Sidebar';
import { Workbench, useNarrowWorkbench } from './Workbench';
import { ContinuitySettings } from './ContinuitySettings';
import { useWorkbenchContinuity } from './useWorkbenchContinuity';
import {
  defaultLayout,
  defaultSidebar,
  adoptReadingPositions,
  rememberPosition,
  removesProtectedOwners,
  restoreLayout,
  restoreShortcut,
  restoreSidebar,
  type Preferences,
  type ReadingPositions,
} from './workbenchPreferences';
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

const noPositions: SavedPosition[] = [];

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
type Draft = DraftInput & {
  editing?: boolean;
  importing?: boolean;
  attachmentError?: string;
  textRevision?: number;
  modelSelection?: ModelSelection;
};
const emptyDraft: Draft = { text: '', attachments: emptyAttachments };
const hasDraft = (draft: DraftInput) => Boolean(draft.text || draft.attachments.length);
const canSendImage = (
  state: RuntimeClient['state'],
  profile?: Pick<AgentProfile, 'profileId' | 'agentKind'>,
) => state.profileStatus !== undefined && hasAgentCapability(state, profile, 'Turn.startImage');

type Confirmed = (receipt: OperationReceipt) => void;

type Recovery = {
  operationId: string;
  confirm: Confirmed;
  continuation?: boolean;
  checked?: boolean;
  released?: boolean;
};

type Notice = {
  text: string;
  recovery?: Recovery;
};

type ContinueConfirmation = {
  params: TurnContinueAfterUnknownParams;
  connection: RuntimeClient['state'];
  draft: Draft;
  selectionVersion: number;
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

const continuationConflicts: Partial<Record<ErrorReason, string>> = {
  stale_revision: labels.continueUnknownHistoryChanged,
  stale_turn: labels.continueUnknownTurnChanged,
  session_busy: labels.continueUnknownBusy,
};

function describeError(error: unknown, continuation = false) {
  if (error instanceof RequestError && error.reason) {
    return (
      (continuation ? continuationConflicts[error.reason] : undefined) ??
      conflictMessages[error.reason] ??
      error.message
    );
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
  const [drafts, setDrafts] = useState(new Map<string, Draft>());
  const [queued, setQueued] = useState(new Map<string, Draft>());
  const [sendShortcut, setSendShortcut] = useState<SendShortcut>('enter');
  const [layout, setLayout] = useState(defaultLayout);
  const [sidebarPreferences, setSidebarPreferences] = useState(defaultSidebar);
  const [positions, setPositions] = useState(noPositions);
  const [lastSessionId, setLastSessionId] = useState<string>();
  const [agentControlsKey, setAgentControlsKey] = useState<string>();
  const [draftProfiles, setDraftProfiles] = useState(new Map<string, Readonly<AgentProfile>>());
  const [notices, setNotices] = useState(new Map<string, Notice>());
  const [pending, setPending] = useState(new Set<string>());
  const [sent, setSent] = useState(new Map<string, { turnId: string; draft: Draft }>());
  const [focusVersion, setFocusVersion] = useState(0);
  const inflight = useRef(new Set<string>());
  const selected = useRef(currentId);
  const selectionVersion = useRef(0);
  const continueDialog = useRef<HTMLDialogElement>(null);
  const continueConfirmation = useRef<ContinueConfirmation | undefined>(undefined);

  const connection = useRuntime(client);
  const { badges, markRead } = useSessionActivity(client);
  const [readingPositions] = useState<ReadingPositions>(() => new Map());
  const [initialReadingPosition, setInitialReadingPosition] =
    useState<ReturnType<typeof adoptReadingPositions>>();
  const connected = connection.status === 'ready';
  const canList = hasRuntimeCapability(connection, 'Session.list');
  const list = useSessions(client, canList);
  const { view, retry } = useSession(client, currentId, list.putSession);
  const snapshot = view?.snapshot;
  const key = currentId ?? organization.draftKey;
  const draft = drafts.get(key) ?? emptyDraft;
  const value = draft.text;
  const deferred = queued.get(key);
  const notice = notices.get(key);
  const items = snapshot?.timeline.items ?? noItems;
  const canReadHistory = hasAgentCapability(connection, snapshot?.session, 'Session.history');
  const historyAccess =
    view?.status === 'ready' && canReadHistory
      ? 'available'
      : snapshot && view?.status === 'reconnecting' && (!connected || canReadHistory)
        ? 'paused'
        : 'unavailable';
  const historyView = useConversationHistory(
    client,
    currentId,
    items,
    snapshot?.timeline.earlier ?? 'unknown',
    historyAccess,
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
  const canInspectAgent = Boolean(
    selectedProfile && hasAgentCapability(connection, selectedProfile, 'Agent.inspect'),
  );
  const { inspect, inspection, isCurrentConnection } = useAgentInspection(
    client,
    key,
    selectedProfile,
    canInspectAgent,
  );
  const catalog = inspection?.status === 'ready' ? inspection.result : undefined;
  const selection = draft.modelSelection;
  const modelOptions =
    selection && resolveModelSelection(selection, selectedProfile, catalog, false);
  const allowImage = canSendImage(connection, selectedProfile);
  const image = draft.attachments.find(
    (attachment): attachment is ImageAttachment => attachment.kind === 'image',
  );
  const allowsSelectedImage =
    !selection || Boolean(resolveModelSelection(selection, selectedProfile, catalog, true));
  const modelIssue =
    selection &&
    (!modelOptions
      ? labels.modelSelectionRequired
      : image && !allowsSelectedImage
        ? labels.imageModelUnavailable
        : '');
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
  const {
    running,
    maySend,
    mayStop,
    mayRespond,
    mayRelease,
    mayQueryReceipt,
    mayContinueAfterUnknown,
    readOnly,
  } = sessionActions({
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
  const authorizedSessionId =
    view?.status === 'ready' && snapshot?.session.sessionId === currentId ? currentId : null;
  const observedModel = authorizedSessionId ? sessionModel(snapshot) : undefined;
  const modelStatus = observedModel
    ? labels[observedModel.source] + ': ' + observedModel.name
    : undefined;
  const canConfirmContinuation =
    mayContinueAfterUnknown &&
    Boolean(authorizedSessionId && snapshot?.revision && turn) &&
    !pending.has(key) &&
    !draft.importing &&
    !draft.attachmentError &&
    draft.attachments.length === 0 &&
    !organization.attachment &&
    !selection &&
    validPrompt(draft.text);
  const preferences: Preferences = {
    ...organization.saved,
    layout: { ...layout, ...sidebarPreferences, sendShortcut },
    positions,
    ...(lastSessionId ? { lastSessionId } : {}),
  };
  function hasGroupDraft(ownerId: string) {
    const groupKey = 'draft:' + ownerId;
    const groupDraft = drafts.get(groupKey);
    return Boolean(
      (groupDraft &&
        (hasDraft(groupDraft) || groupDraft.importing || groupDraft.attachmentError)) ||
      queued.has(groupKey) ||
      pending.has(groupKey) ||
      inflight.current.has(groupKey) ||
      notices.get(groupKey)?.recovery ||
      (organization.attachment &&
        (organization.location?.workspaceId === ownerId ||
          organization.location?.projectId === ownerId)),
    );
  }

  function applyBlock(state: WorkbenchState) {
    if (organization.hasPendingAssignments) return 'assignment';
    if (organization.attachment) return 'attachment';
    if (removesProtectedOwners(organization.saved.workspaces, state.workspaces, hasGroupDraft))
      return 'draft';
  }

  function applyPreferences(state: WorkbenchState, initial: boolean) {
    organization.restore(state);
    setLayout(restoreLayout(state.layout));
    setSidebarPreferences(restoreSidebar(state.layout));
    setSendShortcut(restoreShortcut(state.layout));
    setPositions(state.positions);
    setLastSessionId(initial && authorizedSessionId ? authorizedSessionId : state.lastSessionId);
    const initialPosition = adoptReadingPositions(
      readingPositions,
      positions,
      state.positions,
      selected.current,
      initial,
    );
    if (initialPosition) setInitialReadingPosition(initialPosition);
    if (
      initial &&
      state.lastSessionId &&
      !selected.current &&
      selectionVersion.current === 0 &&
      !hasDraft(draft) &&
      !draft.importing &&
      !deferred &&
      !pending.has(key)
    ) {
      selected.current = state.lastSessionId;
      setCurrentId(state.lastSessionId);
    }
  }

  const continuity = useWorkbenchContinuity(
    client,
    connection,
    preferences,
    applyPreferences,
    (state) => !applyBlock(state),
  );

  function rememberReadingPosition(sessionId: string, itemId?: string, offset = 0) {
    if (authorizedSessionId !== sessionId) return;
    setPositions((current) => rememberPosition(current, sessionId, itemId, offset));
  }

  useEffect(() => {
    const onPopState = () => {
      selectionVersion.current++;
      selected.current = sessionIdFromUrl();
      setCurrentId(selected.current);
      if (!selected.current) setLastSessionId(undefined);
      setFocusVersion(0);
    };
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, []);

  useEffect(() => {
    if (!authorizedSessionId) return;
    let active = true;
    queueMicrotask(() => {
      if (active && selected.current === authorizedSessionId) setLastSessionId(authorizedSessionId);
    });
    return () => {
      active = false;
    };
  }, [authorizedSessionId]);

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
        setDrafts((current) => {
          const editing = current.get(currentId);
          const recovered = restoreFailedInput(previous.draft, editing);
          return recovered === editing ? current : new Map(current).set(currentId, recovered);
        });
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
    if (!id) setLastSessionId(undefined);
    if (selected.current !== id) {
      const url = new URL(location.href);
      if (id) url.searchParams.set('session', id);
      else url.searchParams.delete('session');
      history.pushState(null, '', url);
      selected.current = id;
      setCurrentId(id);
      setFocusVersion(0);
    }
    if (narrow) setOpen(false);
  }

  function changeDraft(text: string) {
    updateDraft(key, (previous) => ({
      ...previous,
      text,
      textRevision: (previous.textRevision ?? 0) + 1,
    }));
    if (!currentId && text.trim() && draftProfile && !pinnedProfile) {
      setDraftProfiles((previous) => new Map(previous).set(organization.draftKey, draftProfile));
    }
  }

  const quoteIntoDraft = useCallback(
    (message: string) => {
      updateDraft(key, (previous) => ({
        ...previous,
        text: quoteMessage(previous.text, message),
        textRevision: (previous.textRevision ?? 0) + 1,
      }));
      setFocusVersion((number) => number + 1);
    },
    [key],
  );

  function updateDraft(target: string, update: (previous: Draft) => Draft) {
    setDrafts((previous) =>
      new Map(previous).set(target, update(previous.get(target) ?? emptyDraft)),
    );
  }

  function editMessage(text: string) {
    if (hasDraft(draft) || draft.importing) {
      setNotice(key, { text: labels.existingDraft });
      return;
    }
    updateDraft(key, (previous) => ({ ...previous, text, editing: true }));
    setFocusVersion((number) => number + 1);
  }

  function importFiles(files: File[], selection: 'files' | 'directory') {
    if (draft.importing || inflight.current.has(key)) return;
    const target = key;
    if (!currentId && draftProfile && !pinnedProfile) {
      setDraftProfiles((previous) => new Map(previous).set(organization.draftKey, draftProfile));
    }
    updateDraft(target, (draft) => ({ ...draft, importing: true, attachmentError: undefined }));
    void readAttachments(
      files,
      selection,
      (kind, name) => (kind === 'file' ? labels.fileContext(name) : labels.directoryContext(name)),
      allowImage ? normalizeImage : undefined,
    ).then(
      (additions) =>
        updateDraft(target, (previous) => {
          const attachments = appendAttachments(previous.attachments, additions);
          return {
            ...previous,
            attachments: attachments ?? previous.attachments,
            importing: false,
            attachmentError: attachments ? undefined : labels.attachmentError,
          };
        }),
      () =>
        updateDraft(target, (previous) => ({
          ...previous,
          importing: false,
          attachmentError: labels.attachmentError,
        })),
    );
  }

  const restorable =
    Boolean(deferred) &&
    !hasDraft(draft) &&
    !pending.has(key) &&
    !draft.importing &&
    !draft.attachmentError &&
    !draft.modelSelection;
  const queueable =
    running &&
    !deferred &&
    queued.size < 16 &&
    (Boolean(value.trim()) || draft.attachments.length > 0) &&
    !organization.attachment &&
    !locked &&
    !draft.importing &&
    !draft.attachmentError &&
    !pending.has(key);

  function clearQueued() {
    setQueued((previous) => {
      const remaining = new Map(previous);
      remaining.delete(key);
      return remaining;
    });
  }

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

  function setNotice(id: string, next?: Notice | ((current: Notice | undefined) => Notice)) {
    setNotices((previous) => {
      const updated = new Map(previous);
      const notice = typeof next === 'function' ? next(previous.get(id)) : next;
      if (notice) updated.set(id, notice);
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
    continuation = previousRecovery?.continuation,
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
          (continuation && reason && continuationConflicts[reason]) ||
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
          continuation,
          checked: Boolean(previousRecovery && receipt.status === 'outcomeUnknown'),
          released: previousRecovery?.released && receipt.status === 'outcomeUnknown',
        },
      });
    }
    return false;
  }

  async function write(
    id: string,
    request: () => Promise<OperationReceipt>,
    confirm: Confirmed,
    continuation = false,
  ) {
    if (!continuation) setNotice(id);
    let receipt: OperationReceipt;
    try {
      receipt = await request();
    } catch (error) {
      if (error instanceof RequestError && error.operationId && error.code === 'outcome_unknown') {
        setNotice(id, {
          text: '执行结果未确认，草稿已保留。',
          recovery: { operationId: error.operationId, confirm, continuation },
        });
        return false;
      }
      if (continuation) {
        setNotice(id, (current) => ({ ...current, text: describeError(error, continuation) }));
        return false;
      }
      throw error;
    }
    return applyReceipt(id, receipt, confirm, undefined, continuation);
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

  function recordSentTurn(sessionId: string, receipt: OperationReceipt) {
    const turnId = receipt.details?.turnId;
    if (turnId) setSent((current) => new Map(current).set(sessionId, { turnId, draft }));
    setDrafts((previous) => {
      const current = previous.get(sessionId);
      if (!current) return previous;
      const remaining = new Map(previous);
      if (current === draft) {
        if (selection) remaining.set(sessionId, { ...emptyDraft, modelSelection: selection });
        else remaining.delete(sessionId);
      } else {
        const submitted = new Set(draft.attachments.map(({ id }) => id));
        remaining.set(sessionId, {
          ...current,
          text:
            current.textRevision === draft.textRevision && current.text === draft.text
              ? ''
              : current.text,
          attachments: current.attachments.filter(({ id }) => !submitted.has(id)),
        });
      }
      return remaining;
    });
  }

  function proposeContinuation() {
    if (!canConfirmContinuation || !authorizedSessionId || !snapshot || !turn) return;
    continueConfirmation.current = {
      params: {
        sessionId: authorizedSessionId,
        expectedRevision: snapshot.revision,
        previousTurnId: turn.turnId,
        text: draft.text,
      },
      connection,
      draft,
      selectionVersion: selectionVersion.current,
    };
    continueDialog.current?.showModal();
  }

  function confirmContinuation() {
    const confirmed = continueConfirmation.current;
    continueConfirmation.current = undefined;
    continueDialog.current?.close();
    if (!confirmed) return;
    const { params } = confirmed;
    if (
      !canConfirmContinuation ||
      confirmed.connection !== client.state ||
      confirmed.selectionVersion !== selectionVersion.current ||
      confirmed.draft !== draft ||
      params.sessionId !== authorizedSessionId ||
      params.expectedRevision !== snapshot?.revision ||
      params.previousTurnId !== turn?.turnId
    ) {
      setNotice(params.sessionId, (current) => ({
        ...current,
        text: labels.continueUnknownChanged,
      }));
      return;
    }
    void withPending(params.sessionId, async () => {
      await write(
        params.sessionId,
        () => client.continueAfterUnknown(params),
        (receipt) => recordSentTurn(params.sessionId, receipt),
        true,
      );
    });
  }

  function send() {
    if (
      running ||
      !maySend ||
      inflight.current.has(key) ||
      draft.importing ||
      draft.attachmentError ||
      modelIssue ||
      (image && !allowImage)
    )
      return;
    if (!currentId && (!draftProfile || !agentAvailable)) return;
    const version = selectionVersion.current;
    const attachment = organization.attachment;
    const text = preparePrompt(draft, attachment?.text);
    if (!validPrompt(text)) {
      setNotice(key, { text: labels.promptSize });
      return;
    }
    const releaseAssignment = currentId ? undefined : organization.reserveDraftAssignment();
    if (releaseAssignment === false) {
      setNotice(key, { text: labels.organizationLimits.assignments });
      return;
    }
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
            const stillSelected = selectionVersion.current === version;
            if (!organization.created(target, stillSelected))
              throw new Error(labels.organizationLimits.assignments);
            createdId = target;
            setDrafts((previous) => {
              const moved = new Map(previous);
              if (!moved.has(target)) moved.set(target, draft);
              if ((moved.get(key) ?? emptyDraft) === draft) moved.delete(key);
              return moved;
            });
            void list.loadPage(null);
            if (stillSelected) choose(target);
          },
        );
        if (!created || !createdId) return;
        id = createdId;
        retarget(id);
        const createdSnapshot = await waitForSnapshot(client, id);
        if (
          createdSnapshot.session.profileId !== selectedProfile?.profileId ||
          createdSnapshot.session.agentKind !== selectedProfile?.agentKind
        ) {
          throw new Error(labels.agentUnavailable);
        }
        revision = createdSnapshot.revision;
      }
      if (!revision) throw new Error('等待会话同步后再发送，草稿已保留。');
      const sessionId = id;
      const expectedRevision = revision;
      if (attachment && attachment.workspaceId !== organization.workspaceForSend(sessionId)) {
        throw new Error(labels.contextChanged);
      }
      if (!validPrompt(text)) throw new Error(labels.promptSize);
      if (
        modelOptions &&
        (!isCurrentConnection() ||
          !hasAgentCapability(client.state, selectedProfile, 'Agent.inspect'))
      ) {
        throw new Error(labels.modelSelectionRequired);
      }
      if (image && !canSendImage(client.state, selectedProfile)) {
        throw new Error(labels.imageUnavailable);
      }
      await write(
        sessionId,
        () =>
          image
            ? client.startImage({
                sessionId,
                expectedRevision,
                text,
                pngBase64: image.pngBase64,
                ...modelOptions,
              })
            : client.startTurn({ sessionId, expectedRevision, text, ...modelOptions }),
        (receipt) => {
          if (attachment) organization.clearAttachment(attachment);
          recordSentTurn(sessionId, receipt);
        },
      );
    }).finally(releaseAssignment);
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
      modelStatus={modelStatus}
      open={open}
      setOpen={setOpen}
      narrow={narrow}
      onMemory={organization.openMemory}
      sendShortcut={sendShortcut}
      setSendShortcut={setSendShortcut}
      layout={layout}
      setLayout={setLayout}
      continuitySettings={
        <ContinuitySettings
          continuity={continuity}
          preferences={preferences}
          sessionId={authorizedSessionId}
          text={draft.text}
          applyBlock={continuity.conflict?.state && applyBlock(continuity.conflict.state)}
          canRestore={
            !hasDraft(draft) &&
            !draft.importing &&
            !draft.attachmentError &&
            !organization.attachment &&
            !pending.has(key)
          }
          onRestore={(text) => {
            if (!authorizedSessionId || organization.attachment || pending.has(key)) return;
            updateDraft(authorizedSessionId, (current) =>
              hasDraft(current) || current.importing || current.attachmentError
                ? current
                : { ...current, text, textRevision: (current.textRevision ?? 0) + 1 },
            );
          }}
        />
      }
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
          hasGroupDraft={hasGroupDraft}
          preferences={sidebarPreferences}
          updatePreferences={(value) =>
            setSidebarPreferences((current) => ({ ...current, ...value }))
          }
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
                initialReadingPosition={
                  initialReadingPosition?.sessionId === currentId
                    ? initialReadingPosition.position
                    : undefined
                }
                onReadingPosition={rememberReadingPosition}
                onReadLatest={markLatestRead}
                agentName={agentName}
                items={historyView.items}
                liveItems={items}
                history={historyView.status}
                running={running && requests.length === 0}
                requestCount={requests.length}
                onChangeSelect={showChange}
                onQuote={quoteIntoDraft}
                onEdit={maySend && !running && !pending.has(key) ? editMessage : undefined}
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
                {finishedWithoutReply(turn, historyView.items, requests.length) && (
                  <p className="timeline-note" role="status">
                    {labels.noPublicReply}
                  </p>
                )}
              </Conversation>
            )}
            <div className="compose-area">
              {(failure || turn?.status === 'unknown') && (
                <div className="message-error" role="alert">
                  <AlertCircle size={16} />
                  <div>
                    {failure && <div>{failure}</div>}
                    {turn?.status === 'unknown' && <div>{labels.unknownTurn}</div>}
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
                    {mayContinueAfterUnknown && (
                      <>
                        <small>{labels.continueUnknownRequirements}</small>
                        <div className="message-error-actions">
                          <button
                            type="button"
                            disabled={!canConfirmContinuation}
                            onClick={proposeContinuation}
                          >
                            {labels.continueUnknown}
                          </button>
                        </div>
                      </>
                    )}
                  </div>
                </div>
              )}
              <dialog
                ref={continueDialog}
                className="workbench-dialog"
                aria-labelledby="continue-unknown-title"
                aria-describedby="continue-unknown-description"
                onClose={() => {
                  if (!continueDialog.current?.open) continueConfirmation.current = undefined;
                }}
              >
                <header className="workbench-dialog-header">
                  <h2 id="continue-unknown-title">{labels.unknownTurn}</h2>
                </header>
                <p id="continue-unknown-description">{labels.continueUnknownDisclosure}</p>
                <form method="dialog" className="continue-unknown-actions">
                  <button className="workbench-button">{labels.continueUnknownCancel}</button>
                  <button type="button" className="workbench-button" onClick={confirmContinuation}>
                    {labels.continueUnknownConfirm}
                  </button>
                </form>
              </dialog>
              <Composer
                key={key}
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
                hasPayload={Boolean(
                  value.trim() ||
                  draft.attachments.some(({ kind }) => kind !== 'image') ||
                  organization.attachment,
                )}
                onChange={changeDraft}
                onSend={send}
                onStop={() => {
                  if (mayStop && currentId && turn) {
                    relay(() => client.stopTurn({ sessionId: currentId, turnId: turn.turnId }));
                  }
                }}
                running={running}
                canSend={
                  maySend &&
                  (currentId !== null || agentAvailable) &&
                  (!image || allowImage) &&
                  !modelIssue
                }
                canStop={mayStop}
                busy={pending.has(key)}
                focusVersion={focusVersion}
                projectName={organization.projectName}
                onMemory={organization.openMemory}
                memoryAttached={Boolean(organization.attachment)}
                shortcut={sendShortcut}
                attachments={draft.attachments}
                attachmentError={draft.attachmentError}
                importing={Boolean(draft.importing)}
                allowImage={allowImage}
                onImport={importFiles}
                onClearAttachmentError={() =>
                  updateDraft(key, (previous) => ({ ...previous, attachmentError: undefined }))
                }
                onRemove={(id) =>
                  updateDraft(key, (previous) => ({
                    ...previous,
                    attachments: previous.attachments.filter((attachment) => attachment.id !== id),
                  }))
                }
                queued={Boolean(deferred)}
                canQueue={queueable}
                canRestore={restorable}
                onQueue={() => {
                  if (!queueable) return;
                  setQueued((previous) => new Map(previous).set(key, draft));
                  updateDraft(key, () => emptyDraft);
                }}
                onRestore={() => {
                  if (!restorable || !deferred) return;
                  updateDraft(key, () => deferred);
                  clearQueued();
                  setFocusVersion((number) => number + 1);
                }}
                onDiscard={clearQueued}
                editing={Boolean(draft.editing)}
                onEndEdit={() => updateDraft(key, (previous) => ({ ...previous, editing: false }))}
                modelLabel={selection?.model}
                nativeCommands={catalog?.commands}
                onAgentControls={() => {
                  setAgentControlsKey(key);
                  if (!inspection) inspect();
                }}
                agentControls={
                  agentControlsKey === key && (
                    <AgentControls
                      profile={selectedProfile}
                      modelStatus={modelStatus}
                      inspect={inspect}
                      inspection={inspection}
                      selected={selection}
                      onSelect={(modelSelection) =>
                        updateDraft(key, (previous) => ({ ...previous, modelSelection }))
                      }
                      onClose={() => setAgentControlsKey(undefined)}
                      canInspect={canInspectAgent}
                      busy={pending.has(key) || locked}
                    />
                  )
                }
              />
              {modelIssue && (
                <p className="compose-hint" role="status">
                  {modelIssue}
                </p>
              )}
              {image && !allowImage && <p className="compose-hint">{labels.imageUnavailable}</p>}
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
