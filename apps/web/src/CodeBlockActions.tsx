import { Button } from '@omuvo/ui';
import { createContext, useContext, useState, useSyncExternalStore, type ReactNode } from 'react';
import { Check, Copy, Save } from 'lucide-react';
import type { CodeBlockActionId, PlatformActions, PlatformActionResult } from '@omuvo/platform';
import { workbenchLabels as labels } from './workbenchLabels';

const ActionContext = createContext<PlatformActions | null>(null);
const presentation = {
  'clipboard.writeText': { title: labels.copyCode, done: labels.codeCopied, icon: Copy },
  'localFiles.saveCode': { title: labels.saveCode, done: labels.codeSaved, icon: Save },
} satisfies Record<CodeBlockActionId, { title: string; done: string; icon: typeof Copy }>;

export function CodeActionProvider({
  actions,
  children,
}: {
  actions: PlatformActions;
  children: ReactNode;
}) {
  return <ActionContext.Provider value={actions}>{children}</ActionContext.Provider>;
}

function ActionButton({
  actions,
  id,
  getText,
}: {
  actions: PlatformActions;
  id: CodeBlockActionId;
  getText: () => string;
}) {
  const [status, setStatus] = useState<PlatformActionResult | 'working'>();
  const action = presentation[id];
  const Icon = status === 'succeeded' ? Check : action.icon;
  const feedback =
    status === 'succeeded'
      ? action.done
      : status === 'failed'
        ? labels.codeActionFailed
        : status === 'unavailable'
          ? labels.codeActionUnavailable
          : undefined;

  async function activate() {
    setStatus('working');
    try {
      setStatus(await actions.run(id, getText()));
    } catch {
      setStatus('failed');
    }
  }

  return (
    <Button type="button" disabled={status === 'working'} onClick={activate}>
      <Icon size={14} aria-hidden="true" />
      {feedback || action.title}
    </Button>
  );
}

function AvailableActions({
  actions,
  getText,
}: {
  actions: PlatformActions;
  getText: () => string;
}) {
  const commands = useSyncExternalStore(actions.subscribe, actions.getSnapshot);
  return (
    <div
      data-code-actions=""
      className="flex flex-wrap justify-end gap-1"
      aria-label={labels.codeActions}
    >
      {commands.map(({ id, status }) =>
        status === 'available' && Object.hasOwn(presentation, id) ? (
          <ActionButton key={id} actions={actions} id={id} getText={getText} />
        ) : null,
      )}
    </div>
  );
}

export function CodeBlockActions({ getText }: { getText: () => string }) {
  const actions = useContext(ActionContext);
  return actions && <AvailableActions actions={actions} getText={getText} />;
}

const noClipboard = () => false;
const noSubscription = () => () => {};

export function MessageCopyAction({ text }: { text: string }) {
  const actions = useContext(ActionContext);
  const available = useSyncExternalStore(
    actions?.subscribe ?? noSubscription,
    actions
      ? () => actions.getSnapshot().some(({ id }) => id === 'clipboard.writeText')
      : noClipboard,
  );
  return (
    actions &&
    available && <ActionButton actions={actions} id="clipboard.writeText" getText={() => text} />
  );
}
