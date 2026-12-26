import { Button, Input } from '@omuvo/ui';
import { useState } from 'react';
import { OrganizationDialog } from './OrganizationDialog';
import type { MemoryNote, Organization } from './organization';
import { workbenchLabels as labels } from './workbenchLabels';

function Note({ note, children }: { note: MemoryNote; children?: React.ReactNode }) {
  return (
    <details className="note-details">
      <summary>{note.title}</summary>
      <small className="text-secondary">
        {labels.noteSource} · {note.source}
      </small>
      <p>{note.text}</p>
      {children}
    </details>
  );
}

function MemoryContents({ organization }: { organization: Organization }) {
  const [editing, setEditing] = useState(false);
  const [title, setTitle] = useState('');
  const [text, setText] = useState('');

  if (!organization.workspaceName) {
    return <p>{labels.memoryScope}</p>;
  }
  return (
    <>
      <p className="text-secondary">{labels.memoryDisclosure}</p>
      {organization.notes.length === 0 && <p>{labels.noNotes}</p>}
      {organization.notes.map((note) => {
        const attached = organization.selectedNote?.id === note.id;
        return (
          <Note key={note.id} note={note}>
            <Button
              aria-pressed={attached}
              onClick={() => {
                if (attached) organization.clearAttachment();
                else {
                  organization.attach(note);
                  organization.closeMemory();
                }
              }}
            >
              {attached ? labels.detachNote : labels.attachNote}
            </Button>
          </Note>
        );
      })}
      {organization.archive && (
        <details className="note-details">
          <summary>
            {organization.archive.name} · {labels.originalArchive}
          </summary>
          <p className="text-secondary">{labels.archiveDisclosure}</p>
          {organization.archive.notes.map((note) => (
            <Note key={note.id} note={note} />
          ))}
        </details>
      )}
      {editing ? (
        <form
          className="grid min-w-0 gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            if (!title.trim() || !text.trim()) return;
            organization.saveNote(title.trim(), text.trim(), organization.path);
            setEditing(false);
            setTitle('');
            setText('');
          }}
        >
          <label className="grid min-w-0 gap-1">
            {labels.noteTitle}
            <Input
              autoFocus
              maxLength={60}
              required
              value={title}
              onChange={(event) => setTitle(event.target.value)}
            />
          </label>
          <label className="grid min-w-0 gap-1">
            {labels.noteBody}
            <textarea
              className="omu-input w-full resize-y"
              maxLength={1000}
              required
              rows={4}
              value={text}
              onChange={(event) => setText(event.target.value)}
            />
          </label>
          <footer className="flex flex-wrap justify-end gap-2">
            <Button onClick={() => setEditing(false)}>{labels.continueUnknownCancel}</Button>
            <Button
              type="submit"
              className="primary-action"
              disabled={!title.trim() || !text.trim()}
            >
              {labels.saveNote}
            </Button>
          </footer>
        </form>
      ) : (
        <Button onClick={() => setEditing(true)}>{labels.newNote}</Button>
      )}
    </>
  );
}

export function MemoryDialog({ organization }: { organization: Organization }) {
  if (!organization.memoryOpen) return null;
  return (
    <OrganizationDialog
      title={
        organization.workspaceName
          ? `${labels.library} · ${organization.workspaceName}`
          : labels.library
      }
      onClose={organization.closeMemory}
    >
      <MemoryContents key={organization.scope} organization={organization} />
    </OrganizationDialog>
  );
}
