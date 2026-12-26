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
    <dialog className="command-palette" ref={dialog} aria-label={labels.commands} onClose={onClose}>
      <Command label={labels.commands}>
        <div className="command-search">
          <Search size={16} />
          <Command.Input placeholder={labels.commands} />
          <kbd>Esc</kbd>
        </div>
        <Command.List>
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
