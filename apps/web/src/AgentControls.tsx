import { useId } from 'react';
import type { AgentInspectResult, AgentProfile } from '@omuvo/protocol/v1';
import type { ModelSelection } from './modelSelection';
import { workbenchLabels as labels } from './workbenchLabels';

export function AgentControls({
  profile,
  modelStatus,
  inspect,
  inspection,
  selected,
  onSelect,
  onClose,
  canInspect,
  busy,
}: {
  profile?: Pick<AgentProfile, 'profileId' | 'agentKind'>;
  modelStatus?: string;
  inspect: () => void;
  inspection?: { status: 'pending' | 'failed' } | { status: 'ready'; result: AgentInspectResult };
  selected?: ModelSelection;
  onSelect: (value?: ModelSelection) => void;
  onClose: () => void;
  canInspect: boolean;
  busy: boolean;
}) {
  const modelLabel = useId();
  const effortLabel = useId();
  const result = inspection?.status === 'ready' ? inspection.result : undefined;
  const model = result?.models.find(({ model }) => model === selected?.model);
  const matchesProfile =
    selected?.profileId === profile?.profileId && selected?.agentKind === profile?.agentKind;
  const effective = matchesProfile ? selected : undefined;
  return (
    <section className="agent-controls" aria-label={labels.agentControls}>
      <div className="composer-secondary">
        <strong>{labels.agentControls}</strong>
        <button
          type="button"
          className="workbench-button"
          onClick={inspect}
          disabled={!canInspect || inspection?.status === 'pending'}
        >
          {labels.inspectAgent}
        </button>
        <button type="button" className="workbench-button" onClick={onClose}>
          {labels.close}
        </button>
      </div>
      <p className="session-model">
        {modelStatus ?? labels.unknownModel}
        {modelStatus && <small>{labels.modelSource}</small>}
      </p>
      {!canInspect && <p>{labels.inspectUnavailable}</p>}
      {inspection?.status === 'pending' && <p role="status">{labels.inspectLoading}</p>}
      {inspection?.status === 'failed' && <p role="status">{labels.inspectFailed}</p>}
      {selected && (
        <div className="composer-secondary">
          <span>
            {labels.selectedModel}: {selected.model}
            {selected.effort && ' / ' + selected.effort}
          </span>
          <button
            type="button"
            className="workbench-button"
            disabled={busy}
            onClick={() => onSelect()}
          >
            {labels.clearModel}
          </button>
        </div>
      )}
      {result && (
        <>
          <dl>
            <dt>{labels.agentToolPolicy}</dt>
            <dd>{labels.toolPolicies[result.policy]}</dd>
            <dt>{labels.agentTools}</dt>
            <dd>{result.tools ? labels.integrationAvailable : labels.integrationUnavailable}</dd>
            <dt>MCP</dt>
            <dd>{result.mcp ? labels.integrationAvailable : labels.integrationUnavailable}</dd>
            <dt>Skills</dt>
            <dd>{result.skills ? labels.integrationAvailable : labels.integrationUnavailable}</dd>
          </dl>
          <p>{labels.catalogStatuses[result.modelStatus]}</p>
          {profile && result.models.length > 0 && (
            <div className="composer-secondary">
              <label>
                <span id={modelLabel}>{labels.selectedModel}</span>{' '}
                <select
                  aria-labelledby={modelLabel}
                  value={effective?.model ?? ''}
                  disabled={busy}
                  onChange={(event) => {
                    const next = event.target.value;
                    if (!next) onSelect();
                    else if (result.models.some(({ model }) => model === next))
                      onSelect({
                        profileId: profile.profileId,
                        agentKind: profile.agentKind,
                        model: next,
                      });
                  }}
                >
                  <option value="">{labels.defaultModel}</option>
                  {effective && !model && (
                    <option value={effective.model} disabled>
                      {effective.model}
                    </option>
                  )}
                  {result.models.map(({ model, label }) => (
                    <option key={model} value={model}>
                      {label}
                    </option>
                  ))}
                </select>
              </label>
              {effective && model && model.efforts.length > 0 && (
                <label>
                  <span id={effortLabel}>{labels.modelEffort}</span>{' '}
                  <select
                    aria-labelledby={effortLabel}
                    value={effective.effort ?? ''}
                    disabled={busy}
                    onChange={(event) =>
                      onSelect({ ...effective, effort: event.target.value || undefined })
                    }
                  >
                    <option value="">{labels.defaultEffort}</option>
                    {effective.effort && !model.efforts.includes(effective.effort) && (
                      <option value={effective.effort} disabled>
                        {effective.effort}
                      </option>
                    )}
                    {model.efforts.map((effort) => (
                      <option key={effort} value={effort}>
                        {effort}
                      </option>
                    ))}
                  </select>
                </label>
              )}
            </div>
          )}
          <p>{labels.modelDisclosure}</p>
        </>
      )}
    </section>
  );
}
