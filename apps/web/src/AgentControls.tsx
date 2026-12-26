import { Select } from '@omuvo/ui';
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
              <span data-selected-model={effective?.model}>
                {labels.selectedModel}{' '}
                <Select
                  aria-label={labels.selectedModel}
                  value={effective ? 'model:' + effective.model : 'default'}
                  disabled={busy}
                  onValueChange={(value) => {
                    if (value === 'default') onSelect();
                    else {
                      const next = result.models.find(({ model }) => 'model:' + model === value);
                      if (next)
                        onSelect({
                          profileId: profile.profileId,
                          agentKind: profile.agentKind,
                          model: next.model,
                        });
                    }
                  }}
                  options={[
                    { value: 'default', label: labels.defaultModel },
                    ...(effective && !model
                      ? [
                          {
                            value: 'model:' + effective.model,
                            label: effective.model,
                            disabled: true,
                          },
                        ]
                      : []),
                    ...result.models.map(({ model, label }) => ({
                      value: 'model:' + model,
                      label,
                    })),
                  ]}
                />
              </span>
              {effective && model && model.efforts.length > 0 && (
                <span data-selected-effort={effective.effort}>
                  {labels.modelEffort}{' '}
                  <Select
                    aria-label={labels.modelEffort}
                    value={effective.effort ? 'effort:' + effective.effort : 'default'}
                    disabled={busy}
                    onValueChange={(value) =>
                      onSelect({
                        ...effective,
                        effort: model.efforts.find((effort) => 'effort:' + effort === value),
                      })
                    }
                    options={[
                      { value: 'default', label: labels.defaultEffort },
                      ...(effective.effort && !model.efforts.includes(effective.effort)
                        ? [
                            {
                              value: 'effort:' + effective.effort,
                              label: effective.effort,
                              disabled: true,
                            },
                          ]
                        : []),
                      ...model.efforts.map((effort) => ({
                        value: 'effort:' + effort,
                        label: effort,
                      })),
                    ]}
                  />
                </span>
              )}
            </div>
          )}
          <p>{labels.modelDisclosure}</p>
        </>
      )}
    </section>
  );
}
