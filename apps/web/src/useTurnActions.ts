import {
  useEffect,
  useRef,
  useState,
  type Dispatch,
  type MutableRefObject,
  type SetStateAction,
} from 'react';
import {
  RequestError,
  type RuntimeClient,
  type SubscriptionState,
  type TurnContinueAfterUnknownParams,
} from '@omuvo/client';
import type { AgentProfile, OperationReceipt } from '@omuvo/protocol/v1';
import {
  emptyAttachments,
  preparePrompt,
  restoreFailedInput,
  validPrompt,
  type DraftInput,
  type ImageAttachment,
} from './composerDraft';
import type { ModelSelection } from './modelSelection';
import type { useOrganization } from './organization';
import { hasAgentCapability, sessionActions } from './sessionActions';
import { waitForSnapshot } from './useSessions';
import { conflictMessages, continuationConflicts, describeError } from './errorMessages';
import { workbenchLabels as labels } from './workbenchLabels';

export type Draft = DraftInput & {
  editing?: boolean;
  importing?: boolean;
  attachmentError?: string;
  textRevision?: number;
  modelSelection?: ModelSelection;
};

export const emptyDraft: Draft = { text: '', attachments: emptyAttachments };

type Confirmed = (receipt: OperationReceipt) => void;

export type Recovery = {
  operationId: string;
  confirm: Confirmed;
  continuation?: boolean;
  checked?: boolean;
  released?: boolean;
};

export type Notice = {
  text: string;
  recovery?: Recovery;
};

type ContinueConfirmation = {
  params: TurnContinueAfterUnknownParams;
  connection: RuntimeClient['state'];
  draft: Draft;
  selectionVersion: number;
};

export function canSendImage(
  state: RuntimeClient['state'],
  profile?: Pick<AgentProfile, 'profileId' | 'agentKind'>,
) {
  return state.profileStatus !== undefined && hasAgentCapability(state, profile, 'Turn.startImage');
}

interface UseTurnActionsOptions {
  client: RuntimeClient;
  connection: RuntimeClient['state'];
  view: SubscriptionState | undefined;
  currentId: string | null;
  authorizedSessionId: string | null;
  key: string;
  draft: Draft;
  setDrafts: Dispatch<SetStateAction<Map<string, Draft>>>;
  selection: ModelSelection | undefined;
  modelOptions: { model: string; effort?: string } | undefined;
  modelIssue: string | undefined;
  image: ImageAttachment | undefined;
  allowImage: boolean;
  selectedProfile: Pick<AgentProfile, 'profileId' | 'agentKind'> | undefined;
  draftProfile: Readonly<AgentProfile> | undefined;
  pinnedProfile: Readonly<AgentProfile> | undefined;
  agentAvailable: boolean;
  setDraftProfiles: Dispatch<SetStateAction<Map<string, Readonly<AgentProfile>>>>;
  organization: ReturnType<typeof useOrganization>;
  loadFirstPage: (cursor: null) => Promise<void>;
  choose: (id: string | null) => void;
  selectionVersion: MutableRefObject<number>;
  isCurrentConnection: () => boolean;
}

export function useTurnActions({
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
  loadFirstPage,
  choose,
  selectionVersion,
  isCurrentConnection,
}: UseTurnActionsOptions) {
  const [notices, setNotices] = useState(new Map<string, Notice>());
  const [pending, setPending] = useState(new Set<string>());
  const [sent, setSent] = useState(new Map<string, { turnId: string; draft: Draft }>());
  const inflight = useRef(new Set<string>());
  const continueDialog = useRef<HTMLDialogElement>(null);
  const continueConfirmation = useRef<ContinueConfirmation | undefined>(undefined);

  const snapshot = view?.snapshot;
  const turn = snapshot?.turn;
  const notice = notices.get(key);
  const recovery = notice?.recovery;
  const locked = Boolean(recovery && !recovery.released);
  const actions = sessionActions({
    connection,
    agent: selectedProfile,
    view,
    existingSession: currentId !== null,
    locked,
    receiptChecked: Boolean(recovery?.checked),
  });
  const canConfirmContinuation =
    actions.mayContinueAfterUnknown &&
    Boolean(authorizedSessionId && snapshot?.revision && turn) &&
    !pending.has(key) &&
    !draft.importing &&
    !draft.attachmentError &&
    draft.attachments.length === 0 &&
    !organization.attachment &&
    !selection &&
    validPrompt(draft.text);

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
  }, [currentId, sent, setDrafts, turn]);

  function setNotice(id: string, next?: Notice | ((current: Notice | undefined) => Notice)) {
    setNotices((previous) => {
      const updated = new Map(previous);
      const updatedNotice = typeof next === 'function' ? next(previous.get(id)) : next;
      if (updatedNotice) updated.set(id, updatedNotice);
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
    if (!recovery || !actions.mayQueryReceipt) return;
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

  function clearContinueConfirmation() {
    if (!continueDialog.current?.open) continueConfirmation.current = undefined;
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
      actions.running ||
      !actions.maySend ||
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
            void loadFirstPage(null);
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

  return {
    ...actions,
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
  };
}
