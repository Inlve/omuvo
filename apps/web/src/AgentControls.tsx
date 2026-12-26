import { useLayoutEffect, useRef } from 'react';
import { Button, IconButton, Select } from '@omuvo/ui';
import { X } from 'lucide-react';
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
  const close = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    const opener = document.activeElement;
    close.current?.focus();
    return () => {
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
    };
  }, []);
  const result = inspection?.status === 'ready' ? inspection.result : undefined;
  const model = result?.models.find(({ model }) => model === selected?.model);
  const matchesProfile =
    selected?.profileId === profile?.profileId && selected?.agentKind === profile?.agentKind;
  const effective = matchesProfile ? selected : undefined;
  return (
    <section
      className="mb-2 max-h-[min(40dvh,360px)] overflow-auto rounded-lg bg-canvas p-3 text-xs wrap-anywhere text-secondary"
      aria-label={labels.agentControls}
      onKeyDown={(event) => {
        if (
          event.key === 'Escape' &&
          !event.defaultPrevented &&
          !event.nativeEvent.isComposing &&
          event.currentTarget.contains(event.target as Node)
        ) {
          event.preventDefault();
          onClose();
        }
      }}
    >
      <div className="flex flex-wrap items-center gap-2">
        <strong className="mr-auto text-primary">{labels.agentControls}</strong>
        <Button onClick={inspect} disabled={!canInspect || inspection?.status === 'pending'}>
          {labels.inspectAgent}
        </Button>
        <IconButton ref={close} aria-label={labels.close} onClick={onClose}>
          <X size={16} />
        </IconButton>
      </div>
      <p className="font-code tabular-nums">
        {modelStatus ?? labels.unknownModel}
        {modelStatus && <small className="mt-1 block">{labels.modelSource}</small>}
      </p>
      {!canInspect && <p>{labels.inspectUnavailable}</p>}
      {inspection?.status === 'pending' && <p role="status">{labels.inspectLoading}</p>}
      {inspection?.status === 'failed' && <p role="status">{labels.inspectFailed}</p>}
      {selected && (
        <div className="flex flex-wrap items-center gap-2">
          <span>
            {labels.selectedModel}: {selected.model}
            {selected.effort && ' / ' + selected.effort}
          </span>
          <Button disabled={busy} onClick={() => onSelect()}>
            {labels.clearModel}
          </Button>
        </div>
      )}
      {result && (
        <>
          <dl className="grid grid-cols-[max-content_1fr] gap-x-3 gap-y-1 [&_dd]:m-0">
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
            <div className="flex flex-wrap items-center gap-2">
              <span className="grid min-w-0 gap-1" data-selected-model={effective?.model}>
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
                <span className="grid min-w-0 gap-1" data-selected-effort={effective.effort}>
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
