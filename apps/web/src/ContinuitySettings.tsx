import { useState } from 'react';
import { MAX_SAVED_DRAFTS, MAX_WORKBENCH_STATE_BYTES } from '@omuvo/protocol/v1';
import { validPrompt } from './composerDraft';
import type { useWorkbenchContinuity } from './useWorkbenchContinuity';
import { workbenchLabels as labels } from './workbenchLabels';
import { withSavedDrafts, type Preferences } from './workbenchPreferences';

export function ContinuitySettings({
  continuity,
  preferences,
  sessionId,
  text,
  onRestore,
  canRestore,
  canApply,
}: {
  continuity: ReturnType<typeof useWorkbenchContinuity>;
  preferences: Preferences;
  sessionId: string | null;
  text: string;
  onRestore: (text: string) => void;
  canRestore: boolean;
  canApply: boolean;
}) {
  const [confirmation, setConfirmation] = useState<{
    target: 'all' | 'drafts';
    revision: string;
  }>();
  const { available, busy, clearRevision, conflict, editable, issue, ready, record } = continuity;
  const saved = record?.state;
  const effectiveState = conflict ? conflict.state : saved;
  const drafts = saved?.drafts;
  const archivedDraft = drafts?.find((draft) => draft.sessionId === sessionId);
  const nextDraftState =
    sessionId && drafts && validPrompt(text) && (archivedDraft || drafts.length < MAX_SAVED_DRAFTS)
      ? withSavedDrafts(preferences, [
          ...drafts.filter((draft) => draft.sessionId !== sessionId),
          { sessionId, text },
        ])
      : undefined;
  const overBudget = Boolean(
    nextDraftState &&
    new TextEncoder().encode(JSON.stringify(nextDraftState)).length > MAX_WORKBENCH_STATE_BYTES,
  );
  const targetRevision = confirmation?.target === 'all' ? clearRevision : record?.revision;
  const confirmClear = confirmation?.revision === targetRevision ? confirmation?.target : undefined;

  function requestClear(target: 'all' | 'drafts') {
    const revision = target === 'all' ? clearRevision : editable ? record?.revision : undefined;
    if (revision) setConfirmation({ target, revision });
  }

  function clear() {
    if (confirmClear === 'all' && clearRevision) continuity.clear(clearRevision);
    else if (confirmClear === 'drafts' && editable)
      continuity.setState(withSavedDrafts(preferences, undefined));
    setConfirmation(undefined);
  }

  return (
    <section className="continuity-settings" aria-label={labels.continuity}>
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
          {issue && <p role="alert">{labels.continuityIssues[issue]}</p>}
          {conflict && (
            <>
              <p role="alert">{labels.continuityConflict}</p>
              <div className="composer-secondary">
                <button
                  type="button"
                  className="workbench-button"
                  disabled={busy || !canApply}
                  onClick={continuity.useRuntimeState}
                >
                  {labels.continuityUseRuntime}
                </button>
                {conflict.state && (
                  <button
                    type="button"
                    className="workbench-button"
                    disabled={busy}
                    onClick={continuity.saveLocalPreferences}
                  >
                    {labels.continuityUseLocal}
                  </button>
                )}
              </div>
              {!canApply && <p>{labels.continuityDetachMemory}</p>}
            </>
          )}
          <div className="composer-secondary">
            <button
              type="button"
              className="workbench-button"
              disabled={busy}
              onClick={() => void continuity.refresh()}
            >
              {labels.continuityRefresh}
            </button>
            {effectiveState && (
              <button
                type="button"
                className="workbench-button"
                disabled={!clearRevision}
                onClick={() => requestClear('all')}
              >
                {labels.continuityDisable}
              </button>
            )}
            {!conflict &&
              (saved ? (
                issue === 'write' && (
                  <button
                    type="button"
                    className="workbench-button"
                    disabled={!editable}
                    onClick={continuity.saveLocalPreferences}
                  >
                    {labels.continuityUseLocal}
                  </button>
                )
              ) : (
                <button
                  type="button"
                  className="workbench-button"
                  disabled={!editable || !ready}
                  onClick={() => continuity.setState(preferences)}
                >
                  {labels.continuityEnable}
                </button>
              ))}
          </div>
          {saved && !conflict && (
            <>
              <h4>{labels.savedDrafts}</h4>
              <p>{labels.savedDraftDisclosure}</p>
              <div className="composer-secondary">
                {drafts ? (
                  <button
                    type="button"
                    className="workbench-button"
                    disabled={!editable}
                    onClick={() => requestClear('drafts')}
                  >
                    {labels.savedDraftDisable}
                  </button>
                ) : (
                  <button
                    type="button"
                    className="workbench-button"
                    disabled={!editable}
                    onClick={() => continuity.setState(withSavedDrafts(preferences, []))}
                  >
                    {labels.savedDraftEnable}
                  </button>
                )}
                {drafts && sessionId && (
                  <>
                    <button
                      type="button"
                      className="workbench-button"
                      disabled={!editable || !nextDraftState || overBudget}
                      onClick={() => {
                        if (nextDraftState && !overBudget) continuity.setState(nextDraftState);
                      }}
                    >
                      {archivedDraft ? labels.savedDraftReplace : labels.savedDraftSave}
                    </button>
                    {archivedDraft && (
                      <>
                        <button
                          type="button"
                          className="workbench-button"
                          disabled={!editable || !canRestore}
                          onClick={() => onRestore(archivedDraft.text)}
                        >
                          {labels.savedDraftRestore}
                        </button>
                        <button
                          type="button"
                          className="workbench-button"
                          disabled={!editable}
                          onClick={() =>
                            continuity.setState(
                              withSavedDrafts(
                                preferences,
                                drafts.filter((draft) => draft.sessionId !== sessionId),
                              ),
                            )
                          }
                        >
                          {labels.savedDraftRemove}
                        </button>
                      </>
                    )}
                  </>
                )}
              </div>
              {drafts && !sessionId && <p>{labels.savedDraftChooseSession}</p>}
              {overBudget && <p>{labels.savedDraftOverBudget}</p>}
              {archivedDraft && !canRestore && <p>{labels.savedDraftFieldUsed}</p>}
            </>
          )}
          {confirmClear && (
            <div className="composer-secondary">
              <p>
                {confirmClear === 'drafts'
                  ? labels.savedDraftConfirmClear
                  : labels.continuityConfirmClear}
              </p>
              <button
                type="button"
                className="workbench-button"
                disabled={confirmClear === 'all' ? !clearRevision : !editable}
                onClick={clear}
              >
                {labels.continuityConfirm}
              </button>
              <button
                type="button"
                className="workbench-button"
                onClick={() => setConfirmation(undefined)}
              >
                {labels.close}
              </button>
            </div>
          )}
        </>
      )}
    </section>
  );
}
