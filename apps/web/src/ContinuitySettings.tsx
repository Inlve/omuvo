import { Button } from '@omuvo/ui';
import { useState } from 'react';
import { validPrompt } from './composerDraft';
import { locale } from './i18n';
import type { useWorkbenchContinuity } from './useWorkbenchContinuity';
import { workbenchLabels as labels } from './workbenchLabels';
import { withSavedDrafts, workbenchCapacityIssue, type Preferences } from './workbenchPreferences';

const capacityLabels = {
  'zh-CN': {
    workspaces: '工作区数量超过接续上限。请移除不再需要的工作区分组。',
    projects: '项目总数超过接续上限。请移除不再需要的项目分组。',
    assignments: '会话归类数量超过接续上限。请将部分会话移至未归类。',
    positions: '阅读位置数量超过接续上限。请在部分会话中跳到最新位置。',
    drafts: '已保存的草稿数量达到上限。请删除一份旧草稿。',
    bytes:
      '工作台设置和草稿合计超过 32 KiB。请减少分组、取消部分会话归类，或缩短或删除已保存的草稿。',
    assignmentPending: '请等分组中的会话创建完成，再应用运行层分组。',
    groupedDraft:
      '运行层已移除含本机草稿或待确认操作的分组。请先处理这些草稿或操作，或保留此窗口的分组。',
  },
  en: {
    workspaces: 'The workbench has too many workspace groups. Remove groups you no longer need.',
    projects: 'The workbench has too many project groups. Remove groups you no longer need.',
    assignments: 'The workbench has too many assigned conversations. Move some to Unassigned.',
    positions:
      'The workbench has too many saved reading positions. Jump to the latest message in some conversations.',
    drafts: 'The saved draft limit has been reached. Remove an older saved draft.',
    bytes:
      'Workbench settings and drafts exceed 32 KiB. Remove groups, unassign conversations, or shorten or remove saved drafts.',
    assignmentPending:
      'Wait for the grouped conversation to finish being created before applying Runtime organization.',
    groupedDraft:
      'Runtime settings remove a group with a local draft or pending operation. Finish that work or save this window’s groups.',
  },
}[locale];

export function ContinuitySettings({
  continuity,
  preferences,
  sessionId,
  text,
  onRestore,
  canRestore,
  applyBlock,
}: {
  continuity: ReturnType<typeof useWorkbenchContinuity>;
  preferences: Preferences;
  sessionId: string | null;
  text: string;
  onRestore: (text: string) => void;
  canRestore: boolean;
  applyBlock?: 'assignment' | 'attachment' | 'draft';
}) {
  const [confirmation, setConfirmation] = useState<{
    target: 'all' | 'drafts';
    revision: string;
  }>();
  const {
    available,
    busy,
    capacityIssue,
    clearRevision,
    conflict,
    editable,
    issue,
    ready,
    record,
  } = continuity;
  const saved = record?.state;
  const effectiveState = conflict ? conflict.state : saved;
  const drafts = saved?.drafts;
  const archivedDraft = drafts?.find((draft) => draft.sessionId === sessionId);
  const nextDraftState =
    sessionId && drafts && validPrompt(text)
      ? withSavedDrafts(preferences, [
          ...drafts.filter((draft) => draft.sessionId !== sessionId),
          { sessionId, text },
        ])
      : undefined;
  const draftCapacityIssue = workbenchCapacityIssue(nextDraftState);
  const targetRevision = confirmation?.target === 'all' ? clearRevision : record?.revision;
  const confirmClear = confirmation?.revision === targetRevision ? confirmation?.target : undefined;

  function requestClear(target: 'all' | 'drafts') {
    const revision = target === 'all' ? clearRevision : editable ? record?.revision : undefined;
    if (revision) setConfirmation({ target, revision });
  }

  function clear() {
    if (confirmClear === 'all' && clearRevision) continuity.clear(clearRevision);
    else if (confirmClear === 'drafts' && editable && saved)
      continuity.setState(withSavedDrafts(saved, undefined));
    setConfirmation(undefined);
  }

  return (
    <section
      className="grid gap-2.5 rounded-lg bg-canvas p-3 text-[13px] leading-relaxed [&_h3]:m-0 [&_h4]:m-0 [&_p]:m-0 [&_p]:text-secondary [&_[role=alert]]:text-accent-error"
      aria-label={labels.continuity}
    >
      <h3>{labels.continuity}</h3>
      <p>{labels.continuityDisclosure}</p>
      {!available && <p>{labels.continuityUnavailable}</p>}
      {available && (
        <>
          <p role="status">
            {busy
              ? labels.continuityWorking
              : effectiveState
                ? labels.continuityOn
                : labels.continuityOff}
          </p>
          {capacityIssue && <p role="alert">{capacityLabels[capacityIssue]}</p>}
          {issue && <p role="alert">{labels.continuityIssues[issue]}</p>}
          {conflict && (
            <>
              <p role="alert">{labels.continuityConflict}</p>
              <div className="flex flex-wrap items-center gap-2">
                <Button disabled={busy || Boolean(applyBlock)} onClick={continuity.useRuntimeState}>
                  {labels.continuityUseRuntime}
                </Button>
                {conflict.state && (
                  <Button
                    disabled={busy || Boolean(capacityIssue)}
                    onClick={continuity.saveLocalPreferences}
                  >
                    {labels.continuityUseLocal}
                  </Button>
                )}
              </div>
              {applyBlock && (
                <p>
                  {applyBlock === 'assignment'
                    ? capacityLabels.assignmentPending
                    : applyBlock === 'attachment'
                      ? labels.continuityDetachMemory
                      : capacityLabels.groupedDraft}
                </p>
              )}
            </>
          )}
          <div className="flex flex-wrap items-center gap-2">
            <Button disabled={busy} onClick={() => void continuity.refresh()}>
              {labels.continuityRefresh}
            </Button>
            {effectiveState && (
              <Button disabled={!clearRevision} onClick={() => requestClear('all')}>
                {labels.continuityDisable}
              </Button>
            )}
            {!conflict &&
              (saved ? (
                issue === 'write' && (
                  <Button
                    disabled={!editable || Boolean(capacityIssue)}
                    onClick={continuity.saveLocalPreferences}
                  >
                    {labels.continuityUseLocal}
                  </Button>
                )
              ) : (
                <Button
                  disabled={!editable || !ready || Boolean(capacityIssue)}
                  onClick={() => continuity.setState(preferences)}
                >
                  {labels.continuityEnable}
                </Button>
              ))}
          </div>
          {saved && !conflict && (
            <>
              <h4 className="pt-2">{labels.savedDrafts}</h4>
              <p>{labels.savedDraftDisclosure}</p>
              <div className="flex flex-wrap items-center gap-2">
                {drafts ? (
                  <Button disabled={!editable} onClick={() => requestClear('drafts')}>
                    {labels.savedDraftDisable}
                  </Button>
                ) : (
                  <Button
                    disabled={!editable || Boolean(capacityIssue)}
                    onClick={() => continuity.setState(withSavedDrafts(preferences, []))}
                  >
                    {labels.savedDraftEnable}
                  </Button>
                )}
                {drafts && sessionId && (
                  <>
                    <Button
                      disabled={!editable || !nextDraftState || Boolean(draftCapacityIssue)}
                      onClick={() => {
                        if (nextDraftState && !draftCapacityIssue)
                          continuity.setState(nextDraftState);
                      }}
                    >
                      {archivedDraft ? labels.savedDraftReplace : labels.savedDraftSave}
                    </Button>
                    {archivedDraft && (
                      <>
                        <Button
                          disabled={!editable || !canRestore}
                          onClick={() => onRestore(archivedDraft.text)}
                        >
                          {labels.savedDraftRestore}
                        </Button>
                        <Button
                          disabled={!editable}
                          onClick={() =>
                            continuity.setState(
                              withSavedDrafts(
                                saved,
                                drafts.filter((draft) => draft.sessionId !== sessionId),
                              ),
                            )
                          }
                        >
                          {labels.savedDraftRemove}
                        </Button>
                      </>
                    )}
                  </>
                )}
              </div>
              {drafts && !sessionId && <p>{labels.savedDraftChooseSession}</p>}
              {draftCapacityIssue && draftCapacityIssue !== capacityIssue && (
                <p role="alert">{capacityLabels[draftCapacityIssue]}</p>
              )}
              {archivedDraft && !canRestore && <p>{labels.savedDraftFieldUsed}</p>}
            </>
          )}
          {confirmClear && (
            <div className="flex flex-wrap items-center gap-2">
              <p>
                {confirmClear === 'drafts'
                  ? labels.savedDraftConfirmClear
                  : labels.continuityConfirmClear}
              </p>
              <Button
                disabled={confirmClear === 'all' ? !clearRevision : !editable}
                className="primary-action"
                onClick={clear}
              >
                {labels.continuityConfirm}
              </Button>
              <Button onClick={() => setConfirmation(undefined)}>{labels.close}</Button>
            </div>
          )}
        </>
      )}
    </section>
  );
}
