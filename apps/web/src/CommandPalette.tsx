import { useLayoutEffect, useRef } from 'react';
import { Command } from 'cmdk';
import { Search } from 'lucide-react';
import type { SessionSummary } from '@omuvo/protocol/v1';
import { workbenchLabels as labels } from './workbenchLabels';

export function CommandPalette({
  commands,
  sessions,
  onSelect,
  onClose,
}: {
  commands: { label: string; run: () => void }[];
  sessions: SessionSummary[];
  onSelect: (id: string) => void;
  onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useLayoutEffect(() => {
    dialog.current?.showModal();
  }, []);
  function run(action: () => void) {
    dialog.current?.close();
    action();
  }
  return (
    <dialog
      className="omu-surface mt-[min(14vh,100px)] w-[510px] border-none p-1.5"
      ref={dialog}
      aria-label={labels.commands}
      onClose={onClose}
    >
      <Command label={labels.commands}>
        <div className="flex min-w-0 items-center gap-2 p-2 focus-within:inset-ring-1 focus-within:inset-ring-focus">
          <Search size={16} />
          <Command.Input
            className="min-w-0 flex-1 border-none bg-transparent outline-none!"
            placeholder={labels.commands}
          />
          <kbd className="font-code text-[11px] text-muted">Esc</kbd>
        </div>
        <Command.List className="max-h-[min(380px,55dvh)] overflow-auto">
          <Command.Empty>{labels.noCommands}</Command.Empty>
          {commands.map(({ label, run: action }) => (
            <Command.Item key={label} value={label} onSelect={() => run(action)}>
              {label}
            </Command.Item>
          ))}
          <Command.Group heading={labels.conversation}>
            {sessions.map(({ sessionId, title }) => (
              <Command.Item
                key={sessionId}
                value={'session:' + sessionId}
                keywords={[title]}
                onSelect={() => run(() => onSelect(sessionId))}
              >
                {title}
              </Command.Item>
            ))}
          </Command.Group>
        </Command.List>
      </Command>
    </dialog>
  );
}
