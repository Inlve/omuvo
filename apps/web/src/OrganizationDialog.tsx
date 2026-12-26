import { useLayoutEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Button, IconButton } from '@omuvo/ui';
import { X } from 'lucide-react';
import { MAX_SAVED_LABEL_BYTES, type SessionSummary } from '@omuvo/protocol/v1';
import { type Destination, type Organization, type Workspace } from './organization';
import { organizationNameIssue, trimOrganizationName } from './organizationName';
import { groupOwnerIds } from './organizationStructure';
import { workbenchLabels as labels } from './workbenchLabels';

export function OrganizationDialog({
  title,
  children,
  onClose,
}: {
  title: string;
  children: ReactNode;
  onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useId();
  useLayoutEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  return (
    <dialog
      ref={dialog}
      aria-labelledby={heading}
      className="omu-surface w-[510px] border-none p-4 wrap-anywhere"
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
    >
      <header className="mb-3 flex items-center justify-between gap-2">
        <h2 className="m-0 min-w-0 text-[15px]" id={heading}>
          {title}
        </h2>
        <IconButton className="shrink-0" aria-label={labels.close} onClick={onClose}>
          <X size={17} />
        </IconButton>
      </header>
      <div className="grid min-w-0 gap-3 leading-relaxed [&_p]:m-0 [&_[role=alert]]:text-accent-error">
        {children}
      </div>
    </dialog>
  );
}

export type OrganizationAction =
  | { kind: 'workspace' }
  | { kind: 'project'; workspace: Workspace }
  | { kind: 'rename'; destination: Destination; name: string }
  | { kind: 'promote'; workspace: Workspace }
  | { kind: 'move'; session: SessionSummary }
  | { kind: 'remove'; destination: Destination; name: string }
  | { kind: 'archive' }
  | { kind: 'directory'; title: string };

export function OrganizationActionDialog({
  action,
  organization,
  hasGroupDraft,
  onClose,
}: {
  action: OrganizationAction;
  organization: Organization;
  hasGroupDraft: (ownerId: string) => boolean;
  onClose: () => void;
}) {
  const [name, setName] = useState(action.kind === 'rename' ? action.name : '');
  const nameHint = useId();
  const nameError = useId();
  const [directory, setDirectory] = useState('');
  const [target, setTarget] = useState<string>(() => {
    if (action.kind !== 'move') return '';
    const selected = organization.assignments[action.session.sessionId];
    return selected?.projectId ?? selected?.workspaceId ?? '';
  });

  const moving = action.kind === 'move';
  const promoting = action.kind === 'promote';
  const renaming = action.kind === 'rename';
  const editingName = action.kind === 'workspace' || action.kind === 'project' || renaming;
  const editingProject =
    action.kind === 'project' || (renaming && Boolean(action.destination.projectId));
  const needsDirectory = action.kind === 'project' || promoting;
  const targetWorkspace = organization.workspaces.find(({ id }) => id === target);
  const moveDestination = targetWorkspace
    ? { workspaceId: targetWorkspace.id }
    : (organization.workspaces.flatMap(({ id, projects }) =>
        projects
          .filter((project) => project.id === target)
          .map(({ id: projectId }) => ({ workspaceId: id, projectId })),
      )[0] ?? null);
  const projectGroup =
    action.kind === 'project'
      ? action.workspace.id
      : renaming
        ? action.destination.workspaceId
        : undefined;
  const editingId = renaming
    ? (action.destination.projectId ?? action.destination.workspaceId)
    : undefined;
  const siblings = editingProject
    ? (organization.workspaces.find(({ id }) => id === projectGroup)?.projects ?? [])
    : organization.workspaces;
  const normalizedName = trimOrganizationName(name).toLowerCase();
  const nameIssue = editingName ? organizationNameIssue(name) : undefined;
  const showNameError = Boolean(name.length && nameIssue);
  const invalidPromotion = promoting && Boolean(organizationNameIssue(action.workspace.name));
  const duplicate = editingName
    ? siblings.some(
        ({ id, name: existing }) => id !== editingId && existing.toLowerCase() === normalizedName,
      )
    : promoting &&
      targetWorkspace?.projects.some(
        (project) => project.name.toLowerCase() === action.workspace.name.toLowerCase(),
      );
  const targets = promoting
    ? organization.workspaces.filter(({ id }) => id !== action.workspace.id)
    : organization.workspaces;
  const blocked = promoting && (action.workspace.projects.length > 0 || targets.length === 0);
  const capacityIssue =
    action.kind === 'workspace' && !organization.capacity.workspaces
      ? labels.organizationLimits.workspaces
      : (action.kind === 'project' || promoting) && !organization.capacity.projects
        ? labels.organizationLimits.projects
        : moving && !organization.canAssign(action.session.sessionId, moveDestination)
          ? labels.organizationLimits.assignments
          : undefined;
  const valid =
    !duplicate &&
    !nameIssue &&
    !capacityIssue &&
    !invalidPromotion &&
    (!moving || !target || Boolean(moveDestination)) &&
    (!needsDirectory || directory === 'local') &&
    (!promoting || (!blocked && Boolean(targetWorkspace)));

  if (action.kind === 'remove') {
    const { destination } = action;
    const removeBlocked =
      !organization.canRemoveGroup(destination) ||
      groupOwnerIds(organization.workspaces, destination).some(hasGroupDraft);
    return (
      <OrganizationDialog
        title={destination.projectId ? labels.removeProjectGroup : labels.removeWorkspaceGroup}
        onClose={onClose}
      >
        <p>{action.name}</p>
        <p>{labels.removeGroupDisclosure}</p>
        {removeBlocked && <p role="alert">{labels.removeGroupProtected}</p>}
        <footer className="flex flex-wrap justify-end gap-2">
          <Button onClick={onClose}>{labels.close}</Button>
          <Button
            className="primary-action"
            disabled={removeBlocked}
            onClick={() => {
              if (removeBlocked) return;
              organization.removeGroup(destination);
              onClose();
            }}
          >
            {labels.removeGroupConfirm}
          </Button>
        </footer>
      </OrganizationDialog>
    );
  }

  if (action.kind === 'archive') {
    return (
      <OrganizationDialog title={labels.removedGroupArchives} onClose={onClose}>
        <p className="text-secondary">{labels.removedGroupArchiveDisclosure}</p>
        {organization.removedArchives.map(({ id, name, notes }) => (
          <details key={id} className="note-details">
            <summary>{name}</summary>
            {notes.map((note) => (
              <details className="note-details" key={note.id}>
                <summary>{note.title}</summary>
                <small className="text-secondary">{note.source}</small>
                <p>{note.text}</p>
              </details>
            ))}
          </details>
        ))}
      </OrganizationDialog>
    );
  }

  if (action.kind === 'directory') {
    return (
      <OrganizationDialog title={action.title} onClose={onClose}>
        <p>{labels.localDirectory}</p>
        <p className="text-secondary">{labels.directoryDisclosure}</p>
      </OrganizationDialog>
    );
  }
  const title =
    action.kind === 'workspace'
      ? labels.newWorkspace
      : action.kind === 'project'
        ? labels.newProjectIn(action.workspace.name)
        : renaming
          ? editingProject
            ? labels.renameProject
            : labels.renameWorkspace
          : promoting
            ? labels.promoteWorkspace(action.workspace.name)
            : labels.moveSession;

  return (
    <OrganizationDialog title={title} onClose={onClose}>
      {blocked ? (
        <p>
          {action.workspace.projects.length
            ? labels.promotionBlocked
            : labels.promotionNeedsWorkspace}
        </p>
      ) : (
        <form
          className="grid min-w-0 gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            if (!valid) return;
            switch (action.kind) {
              case 'workspace':
                organization.createWorkspace(name);
                break;
              case 'project':
                organization.createProject(action.workspace.id, name);
                break;
              case 'rename':
                organization.rename(action.destination, name);
                break;
              case 'promote':
                organization.promote(action.workspace.id, target);
                break;
              case 'move':
                organization.assign(action.session.sessionId, moveDestination);
                break;
            }
            onClose();
          }}
        >
          {editingName && (
            <>
              <label className="grid min-w-0 gap-1">
                {editingProject ? labels.projectName : labels.workspaceName}
                <textarea
                  className="omu-input w-full resize-y"
                  required
                  rows={1}
                  value={name}
                  aria-invalid={showNameError || undefined}
                  aria-describedby={showNameError ? `${nameHint} ${nameError}` : nameHint}
                  onChange={(event) => setName(event.target.value)}
                  onKeyDown={(event) => {
                    if (
                      event.key === 'Enter' &&
                      !event.shiftKey &&
                      !event.nativeEvent.isComposing
                    ) {
                      event.preventDefault();
                      if (valid) event.currentTarget.form?.requestSubmit();
                    }
                  }}
                />
              </label>
              <span className="text-secondary" id={nameHint}>
                {labels.organizationNameHint(MAX_SAVED_LABEL_BYTES)}
              </span>
              {showNameError && nameIssue && (
                <p role="alert" id={nameError}>
                  {labels.organizationNameIssues[nameIssue]}
                </p>
              )}
            </>
          )}
          {(moving || promoting) && (
            <fieldset className="destination-options">
              <legend>{promoting ? labels.targetWorkspace : labels.targetLocation}</legend>
              {[
                ...(!promoting ? [{ id: '', name: labels.unassignedTarget }] : []),
                ...targets.flatMap((group) => [
                  { id: group.id, name: group.name },
                  ...(moving
                    ? group.projects.map((project) => ({
                        id: project.id,
                        name: group.name + ' / ' + project.name,
                      }))
                    : []),
                ]),
              ].map(({ id, name }) => (
                <label key={id}>
                  <input
                    type="radio"
                    name="target"
                    value={id}
                    required={promoting}
                    checked={target === id}
                    onChange={() => setTarget(id)}
                  />
                  {name}
                </label>
              ))}
            </fieldset>
          )}
          {needsDirectory && (
            <fieldset className="destination-options">
              <legend>{labels.projectFolder}</legend>
              <label>
                <input
                  type="radio"
                  name="directory"
                  value="local"
                  required
                  checked={directory === 'local'}
                  onChange={() => setDirectory('local')}
                />
                {labels.localDirectory}
              </label>
              <span className="text-secondary">{labels.directoryHint}</span>
            </fieldset>
          )}
          {promoting && <p className="text-secondary">{labels.promotionDisclosure}</p>}
          {moving && <p className="text-secondary">{labels.moveDisclosure}</p>}
          {invalidPromotion && <p role="alert">{labels.repairWorkspaceBeforePromotion}</p>}
          {duplicate && <p role="alert">{labels.duplicateName}</p>}
          {capacityIssue && <p role="alert">{capacityIssue}</p>}
          <footer className="flex flex-wrap justify-end gap-2">
            <Button onClick={onClose}>{labels.continueUnknownCancel}</Button>
            <Button type="submit" className="primary-action" disabled={!valid}>
              {renaming
                ? labels.saveOrganizationName
                : promoting
                  ? labels.confirmPromotion
                  : moving
                    ? labels.move
                    : action.kind === 'workspace'
                      ? labels.createWorkspace
                      : labels.createProject}
            </Button>
          </footer>
        </form>
      )}
    </OrganizationDialog>
  );
}
