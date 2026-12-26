import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { X } from 'lucide-react';
import { MAX_SAVED_LABEL_BYTES, type SessionSummary } from '@omuvo/protocol/v1';
import {
  localDirectory,
  type Destination,
  type Organization,
  type Workspace,
} from './organization';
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
  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  return (
    <dialog
      ref={dialog}
      aria-labelledby={heading}
      className="organization-dialog"
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
    >
      <header>
        <h2 id={heading}>{title}</h2>
        <button type="button" className="icon-button" aria-label="关闭" onClick={onClose}>
          <X size={17} />
        </button>
      </header>
      <div className="organization-dialog-body">{children}</div>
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
        <footer>
          <button type="button" onClick={onClose}>
            {labels.close}
          </button>
          <button
            type="button"
            className="organization-primary"
            disabled={removeBlocked}
            onClick={() => {
              if (removeBlocked) return;
              organization.removeGroup(destination);
              onClose();
            }}
          >
            {labels.removeGroupConfirm}
          </button>
        </footer>
      </OrganizationDialog>
    );
  }

  if (action.kind === 'archive') {
    return (
      <OrganizationDialog title={labels.removedGroupArchives} onClose={onClose}>
        <p className="organization-muted">{labels.removedGroupArchiveDisclosure}</p>
        {organization.removedArchives.map(({ id, name, notes }) => (
          <details key={id} className="workspace-memory-note">
            <summary>{name}</summary>
            {notes.map((note) => (
              <details className="workspace-memory-note" key={note.id}>
                <summary>{note.title}</summary>
                <small className="organization-muted">{note.source}</small>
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
        <p>{localDirectory}</p>
        <p className="organization-muted">目录由运行层配置。归类调整保留现有会话的执行目录。</p>
      </OrganizationDialog>
    );
  }
  const title =
    action.kind === 'workspace'
      ? '新建工作区'
      : action.kind === 'project'
        ? `在「${action.workspace.name}」中新建项目`
        : renaming
          ? editingProject
            ? labels.renameProject
            : labels.renameWorkspace
          : promoting
            ? `将「${action.workspace.name}」转为项目`
            : '移动会话';

  return (
    <OrganizationDialog title={title} onClose={onClose}>
      {blocked ? (
        <p>
          {action.workspace.projects.length
            ? '这个工作区包含子项目，无法直接转换。'
            : '请先创建一个工作区来接收此项目。'}
        </p>
      ) : (
        <form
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
              <label>
                {editingProject ? labels.projectName : labels.workspaceName}
                <textarea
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
              <span className="organization-muted" id={nameHint}>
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
            <fieldset className="organization-choices">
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
            <fieldset className="organization-choices">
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
                {localDirectory}
              </label>
              <span className="organization-muted">{labels.directoryHint}</span>
            </fieldset>
          )}
          {promoting && (
            <p className="organization-muted">
              会话和草稿随项目关联，并保留原执行目录。原工作区记忆单独归档。
            </p>
          )}
          {moving && <p className="organization-muted">移动会话会保留原执行目录。</p>}
          {invalidPromotion && <p role="alert">{labels.repairWorkspaceBeforePromotion}</p>}
          {duplicate && <p role="alert">目标位置已有同名条目。</p>}
          {capacityIssue && <p role="alert">{capacityIssue}</p>}
          <footer>
            <button type="button" onClick={onClose}>
              取消
            </button>
            <button type="submit" className="organization-primary" disabled={!valid}>
              {renaming
                ? labels.saveOrganizationName
                : promoting
                  ? '确认转为项目'
                  : moving
                    ? '移动'
                    : action.kind === 'workspace'
                      ? '创建工作区'
                      : '创建项目'}
            </button>
          </footer>
        </form>
      )}
    </OrganizationDialog>
  );
}
