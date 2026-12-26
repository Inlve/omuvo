import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { AlertCircle, PanelRightOpen } from 'lucide-react';
import { Button } from '@omuvo/ui';
import { RuntimeClient } from '@omuvo/client';
import { createPlatformActions } from '@omuvo/platform';
import type {
  AgentProfile,
  InteractionResponse,
  SavedPosition,
  TimelineItem,
  WorkbenchState,
} from '@omuvo/protocol/v1';
import { Composer } from './Composer';
import { AgentControls } from './AgentControls';
import { resolveModelSelection, sessionModel } from './modelSelection';
import { useAgentInspection } from './useAgentInspection';
import {
  appendAttachments,
  readAttachments,
  type DraftInput,
  type ImageAttachment,
  type SendShortcut,
} from './composerDraft';
import { normalizeImage } from './composerImage';
import { CodeActionProvider } from './CodeBlockActions';
import { Conversation, PlanStepsTray } from './Conversation';
import { finishedWithoutReply, quoteMessage } from './conversationReading';
import { ChangesPanel } from './ChangesPanel';
import { MemoryDialog } from './MemoryDialog';
import { RequestCard, UnknownWriteCard } from './RequestCard';
import { Sidebar } from './Sidebar';
import { Welcome } from './Welcome';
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
import { hasAgentCapability, hasRuntimeCapability } from './sessionActions';
import { useConversationHistory } from './useConversationHistory';
import { useRuntime, useSession, useSessionActivity, useSessions } from './useSessions';
import { canSendImage, emptyDraft, useTurnActions, type Draft } from './useTurnActions';
import { workbenchLabels as labels } from './workbenchLabels';
import './styles.css';

const noPositions: SavedPosition[] = [];
const noItems: TimelineItem[] = [];
const hasDraft = (draft: DraftInput) => Boolean(draft.text || draft.attachments.length);

function sessionIdFromUrl() {
  return new URL(location.href).searchParams.get('session');
}

function App({ localModelFixture }: { localModelFixture: boolean }) {
  const [client] = useState(() => new RuntimeClient());
  const [open, setOpen] = useState(() => !matchMedia('(max-width: 680px)').matches);
  const [currentId, setCurrentId] = useState(sessionIdFromUrl);
  const narrow = useNarrowWorkbench(setOpen);
  const organization = useOrganization(currentId);
  const [inspector, setInspector] = useState<{
    sessionId: string;
    changeId?: string;
    activation: number;
  }>();
  const inspectorToggle = useRef<HTMLButtonElement>(null);
  const inspectorOpener = useRef<HTMLButtonElement>(null);
  const restoreInspectorFocus = useRef(false);
  const [drafts, setDrafts] = useState(new Map<string, Draft>());
  const [queued, setQueued] = useState(new Map<string, Draft>());
  const [sendShortcut, setSendShortcut] = useState<SendShortcut>('enter');
  const [layout, setLayout] = useState(defaultLayout);
  const [sidebarPreferences, setSidebarPreferences] = useState(defaultSidebar);
  const [positions, setPositions] = useState(noPositions);
  const [lastSessionId, setLastSessionId] = useState<string>();
  const [agentControlsKey, setAgentControlsKey] = useState<string>();
  const [draftProfiles, setDraftProfiles] = useState(new Map<string, Readonly<AgentProfile>>());
  const [focusVersion, setFocusVersion] = useState(0);
  const selected = useRef(currentId);
  const selectionVersion = useRef(0);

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
  const authorizedSessionId =
    view?.status === 'ready' && snapshot?.session.sessionId === currentId ? currentId : null;

  if (inspector && inspector.sessionId !== authorizedSessionId) setInspector(undefined);

  useLayoutEffect(() => {
    if (inspector) return;
    const opener = inspectorOpener.current;
    inspectorOpener.current = null;
    if (restoreInspectorFocus.current) {
      restoreInspectorFocus.current = false;
      (opener?.isConnected ? opener : inspectorToggle.current)?.focus();
    }
  }, [inspector]);

  const choose = useCallback(
    (id: string | null) => {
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
    },
    [narrow],
  );

  const {
    running,
    maySend,
    mayStop,
    mayRespond,
    mayRelease,
    mayQueryReceipt,
    mayContinueAfterUnknown,
    readOnly,
    canConfirmContinuation,
    clearContinueConfirmation,
    continueDialog,
    inflight,
    locked,
    notice,
    notices,
    pending,
    proposeContinuation,
    confirmContinuation,
    recover,
    recovery,
    relay,
    send,
    setNotice,
  } = useTurnActions({
    client,
    connection,
    view,
    currentId,
    authorizedSessionId,
    key,
    draft,
    setDrafts,
    selection,
    modelOptions,
    modelIssue,
    image,
    allowImage,
    selectedProfile,
    draftProfile,
    pinnedProfile,
    agentAvailable,
    setDraftProfiles,
    organization,
    loadFirstPage: list.loadPage,
    choose,
    selectionVersion,
    isCurrentConnection,
  });

  const activePlan = running
    ? items.findLast(
        (item): item is Extract<TimelineItem, { kind: 'plan' }> =>
          item.kind === 'plan' &&
          item.turnId === turn?.turnId &&
          item.status !== 'cancelled' &&
          item.status !== 'failed',
      )
    : undefined;
  const empty = !currentId || (snapshot && items.length === 0 && !running && requests.length === 0);
  const agentName = currentId
    ? describeAgent(currentSession, localModelFixture)
    : localModelFixture
      ? describeAgent(draftProfile, true)
      : (draftProfile?.label ?? labels.agent);
  const title = currentSession?.title || translate('session.new');
  const observedModel = authorizedSessionId ? sessionModel(snapshot) : undefined;
  const modelStatus = observedModel
    ? labels[observedModel.source] + ': ' + observedModel.name
    : undefined;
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

  const openInspector = useCallback(
    (opener: HTMLButtonElement, changeId?: string) => {
      if (!authorizedSessionId) return;
      inspectorOpener.current = opener;
      setInspector((previous) => ({
        sessionId: authorizedSessionId,
        changeId,
        activation: (previous?.activation ?? 0) + 1,
      }));
    },
    [authorizedSessionId],
  );

  function closeInspector() {
    restoreInspectorFocus.current = true;
    setInspector(undefined);
  }

  function selectAgent(id: string) {
    const profile = availableProfiles.find(({ profileId }) => profileId === id);
    if (!currentId && !inflight.current.has(key) && profile && !locked) {
      setDraftProfiles((previous) => new Map(previous).set(organization.draftKey, profile));
    }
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

  const newSession = useCallback(() => {
    choose(null);
    setFocusVersion((number) => number + 1);
  }, [choose]);
  const updateSidebarPreferences = useCallback(
    (value: Partial<typeof sidebarPreferences>) =>
      setSidebarPreferences((current) => ({ ...current, ...value })),
    [],
  );

  return (
    <Workbench
      sessions={list.sessions}
      onSelect={choose}
      onNew={() => {
        organization.setDraftLocation(null);
        newSession();
      }}
      heading={
        <>
          {organization.path && (
            <span
              className="max-w-[44%] truncate text-xs text-secondary max-[681px]:hidden"
              title={organization.path}
            >
              {organization.path} /
            </span>
          )}
          <h1 title={title}>{title}</h1>
        </>
      }
      headerActions={
        currentId && (
          <Button
            ref={inspectorToggle}
            className="min-h-[26px] shrink-0 bg-transparent py-0 text-xs text-secondary aria-expanded:bg-selected"
            aria-label={labels.inspector}
            title={labels.inspector}
            aria-controls={inspector ? 'session-inspector' : undefined}
            aria-expanded={Boolean(inspector)}
            disabled={!authorizedSessionId}
            onClick={(event) => {
              if (inspector) setInspector(undefined);
              else openInspector(event.currentTarget);
            }}
          >
            <PanelRightOpen size={15} />{' '}
            <span className="max-[681px]:hidden">{labels.inspector}</span>
          </Button>
        )
      }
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
          narrow={narrow}
          setOpen={setOpen}
          onNew={newSession}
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
          updatePreferences={updateSidebarPreferences}
        />
      }
    >
      <main className="flex h-full min-h-0 min-w-0 flex-col bg-canvas">
        {retryable && (
          <div
            role="status"
            data-reconnect-banner=""
            className="grid h-8 flex-none place-items-center bg-accent-pending/10 text-xs"
          >
            {label}
          </div>
        )}
        <div className="@container relative flex min-h-0 flex-1">
          <div
            data-empty={empty || undefined}
            data-inspecting={Boolean(inspector) || undefined}
            className="group/body flex min-h-0 min-w-0 flex-1 flex-col data-empty:overflow-auto @max-[740px]:data-inspecting:invisible"
          >
            {empty ? (
              <Welcome
                localModelFixture={localModelFixture}
                onSuggest={(prompt) => {
                  changeDraft(prompt);
                  setFocusVersion((number) => number + 1);
                }}
              />
            ) : !snapshot || !currentId ? (
              <div className="grid flex-1 place-items-center text-sm text-secondary" role="status">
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
                requests={requests}
                synchronized={view?.status === 'ready'}
                activePlanId={activePlan?.itemId}
                onChangeSelect={openInspector}
                onQuote={quoteIntoDraft}
                onEdit={maySend && !running && !pending.has(key) ? editMessage : undefined}
              >
                {finishedWithoutReply(turn, historyView.items, requests.length) && (
                  <p className="my-1 block text-xs text-secondary" role="status">
                    {labels.noPublicReply}
                  </p>
                )}
              </Conversation>
            )}
            <div
              className="mx-auto flex max-h-[60%] w-full max-w-(--content-width) flex-none flex-col gap-1.5 overflow-auto overscroll-contain px-4 pb-1.5 group-data-empty/body:mt-5 group-data-empty/body:mb-auto group-data-empty/body:max-h-none *:shrink-0 max-[681px]:px-3"
              role="region"
              aria-label={labels.dockName}
            >
              {activePlan && (
                <PlanStepsTray
                  key={JSON.stringify([currentId, activePlan.itemId])}
                  plan={activePlan}
                />
              )}
              <div className="grid max-h-[clamp(90px,60dvh_-_174px,320px)] grid-cols-1 gap-1.5 overflow-auto empty:hidden">
                {snapshot &&
                  currentId &&
                  requests.map((prompt) => (
                    <RequestCard
                      key={JSON.stringify([currentId, prompt.turnId, prompt.interactionId])}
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
                {(failure || turn?.status === 'unknown') && (
                  <UnknownWriteCard uncertain={Boolean(recovery || turn?.status === 'unknown')}>
                    <AlertCircle size={16} />
                    <div>
                      {failure && <div>{failure}</div>}
                      {turn?.status === 'unknown' && <div>{labels.unknownTurn}</div>}
                      {recovery && (
                        <>
                          <small>
                            {labels.operationId} {recovery.operationId}
                          </small>
                          <div className="mt-1 flex flex-wrap gap-2">
                            <Button
                              type="button"
                              disabled={!mayQueryReceipt || pending.has(key)}
                              onClick={recover}
                            >
                              {labels.queryOperation}
                            </Button>
                            {mayRelease && (
                              <Button
                                type="button"
                                disabled={pending.has(key)}
                                onClick={() =>
                                  setNotice(key, {
                                    text: labels.releaseNotice,
                                    recovery: { ...recovery, released: true },
                                  })
                                }
                              >
                                {labels.releaseOperation}
                              </Button>
                            )}
                          </div>
                        </>
                      )}
                      {mayContinueAfterUnknown && (
                        <>
                          <small>{labels.continueUnknownRequirements}</small>
                          <div className="mt-1 flex flex-wrap gap-2">
                            <Button
                              type="button"
                              disabled={!canConfirmContinuation}
                              onClick={proposeContinuation}
                            >
                              {labels.continueUnknown}
                            </Button>
                          </div>
                        </>
                      )}
                    </div>
                  </UnknownWriteCard>
                )}
              </div>
              <dialog
                ref={continueDialog}
                className="omu-surface w-[430px] border-none p-4"
                aria-labelledby="continue-unknown-title"
                aria-describedby="continue-unknown-description"
                onClose={clearContinueConfirmation}
              >
                <header className="[&_h2]:m-0 [&_h2]:text-sm">
                  <h2 id="continue-unknown-title">{labels.unknownTurn}</h2>
                </header>
                <p id="continue-unknown-description">{labels.continueUnknownDisclosure}</p>
                <form method="dialog" className="flex flex-wrap justify-end gap-2">
                  <Button type="submit">{labels.continueUnknownCancel}</Button>
                  <Button type="button" onClick={confirmContinuation}>
                    {labels.continueUnknownConfirm}
                  </Button>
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
                modelLabel={selection ? labels.selectedModel + ': ' + selection.model : modelStatus}
                effort={selection?.effort}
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
                <p className="m-0 text-center text-[11px] text-secondary" role="status">
                  {modelIssue}
                </p>
              )}
              {image && !allowImage && (
                <p className="m-0 text-center text-[11px] text-secondary">
                  {labels.imageUnavailable}
                </p>
              )}
              {selectedAgentUnavailable && (
                <p className="m-0 text-center text-[11px] text-secondary">
                  {labels.agentUnavailable}
                </p>
              )}
              {localModelFixture && (
                <p className="m-0 text-center text-[11px] text-secondary">{labels.localModel}</p>
              )}
            </div>
          </div>
          {inspector && (
            <ChangesPanel
              key={inspector.activation}
              items={historyView.items}
              changeId={inspector.changeId}
              onClose={closeInspector}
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
const root = document.getElementById('root');
if (!root) throw new Error('Missing workbench mount element');
const mount = createRoot(root);
if (
  import.meta.env.DEV &&
  new URLSearchParams(location.search).get('preview') === 'design-system'
) {
  const { DesignSystem } = await import('../preview/DesignSystem');
  mount.render(<DesignSystem />);
} else {
  document.documentElement.lang = locale;
  mount.render(
    <CodeActionProvider actions={createPlatformActions()}>
      <App localModelFixture={localModelFixture} />
    </CodeActionProvider>,
  );
}
