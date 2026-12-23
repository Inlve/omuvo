import { useLayoutEffect, useRef, useState } from 'react';
import type { WorkbenchState } from '@omuvo/protocol/v1';
import { organizationNameIssue, trimOrganizationName } from './organizationName';
import {
  canAssignOrganization,
  groupOwnerIds,
  organizationCapacity,
  removeOrganizationGroup,
  replaceOrganizationWorkspaces,
  type Destination,
  type MemoryNote,
  type OrganizationState,
  type Project,
  type Workspace,
} from './organizationStructure';

type SavedOrganization = Pick<WorkbenchState, 'workspaces' | 'assignments'>;

export type { Destination, MemoryNote, OrganizationState, Project, Workspace };

const emptyOrganization: OrganizationState = {
  workspaces: [],
  assignments: {},
  notes: {},
  archives: {},
};

export const localDirectory = '本机 · Runtime 当前目录';

function resolve(workspaces: Workspace[], destination: Destination | null) {
  const workspace = workspaces.find(({ id }) => id === destination?.workspaceId);
  const project = workspace?.projects.find(({ id }) => id === destination?.projectId);
  return { workspace, project };
}

function locateDraft(
  workspaces: SavedOrganization['workspaces'],
  ownerId: string | null,
): Destination | null {
  if (!ownerId) return null;
  for (const workspace of workspaces) {
    if (workspace.id === ownerId) return { workspaceId: ownerId };
    if (workspace.projects.some(({ id }) => id === ownerId)) {
      return { workspaceId: workspace.id, projectId: ownerId };
    }
  }
  return null;
}

export function useOrganization(currentId: string | null) {
  const [state, setState] = useState(emptyOrganization);
  const latestState = useRef(state);
  const reservations = useRef(new Set<string>());
  const [reservedAssignments, setReservedAssignments] = useState(0);
  const [draftOwnerId, setDraftOwnerId] = useState<string | null>(null);
  const [memoryOpen, setMemoryOpen] = useState(false);
  const [pending, setPending] = useState<{
    scope: string;
    note: MemoryNote;
    attachment: { workspaceId: string; text: string };
  } | null>(null);

  useLayoutEffect(() => {
    latestState.current = state;
  }, [state]);

  const location = currentId
    ? (state.assignments[currentId] ?? null)
    : locateDraft(state.workspaces, draftOwnerId);
  const { workspace, project } = resolve(state.workspaces, location);
  const scope = JSON.stringify([currentId, location]);
  if (pending && pending.scope !== scope) setPending(null);
  const selected =
    pending?.scope === scope && pending.attachment.workspaceId === workspace?.id
      ? pending
      : undefined;
  const capacity = organizationCapacity(state.workspaces, state.assignments, reservedAssignments);

  function createWorkspace(name: string) {
    if (organizationNameIssue(name)) return;
    const next = { id: crypto.randomUUID(), name: trimOrganizationName(name), projects: [] };
    setState((previous) =>
      organizationCapacity(previous.workspaces, previous.assignments).workspaces
        ? { ...previous, workspaces: [...previous.workspaces, next] }
        : previous,
    );
  }

  function createProject(workspaceId: string, name: string) {
    if (organizationNameIssue(name)) return;
    const next: Project = {
      id: crypto.randomUUID(),
      name: trimOrganizationName(name),
      directory: 'local',
    };
    setState((previous) =>
      organizationCapacity(previous.workspaces, previous.assignments).projects
        ? {
            ...previous,
            workspaces: previous.workspaces.map((group) =>
              group.id === workspaceId ? { ...group, projects: [...group.projects, next] } : group,
            ),
          }
        : previous,
    );
  }

  function rename(destination: Destination, name: string) {
    if (organizationNameIssue(name)) return;
    const normalized = trimOrganizationName(name);
    const { workspaceId, projectId } = destination;
    setState((previous) => ({
      ...previous,
      workspaces: previous.workspaces.map((workspace) => {
        if (workspace.id !== workspaceId) return workspace;
        if (!projectId) return { ...workspace, name: normalized };
        return {
          ...workspace,
          projects: workspace.projects.map((project) =>
            project.id === projectId ? { ...project, name: normalized } : project,
          ),
        };
      }),
    }));
  }

  function promote(workspaceId: string, targetId: string) {
    const projectId = workspaceId;
    setState((previous) => {
      const source = previous.workspaces.find(({ id }) => id === workspaceId);
      const target = previous.workspaces.find(({ id }) => id === targetId);
      if (!source || source.projects.length || !target || target === source) return previous;
      if (organizationNameIssue(source.name)) return previous;
      if (!organizationCapacity(previous.workspaces, previous.assignments).projects)
        return previous;
      const project: Project = { id: projectId, name: source.name, directory: 'local' };
      const assignments = { ...previous.assignments };
      for (const id of Object.keys(assignments)) {
        if (assignments[id]?.workspaceId === workspaceId) {
          assignments[id] = { workspaceId: targetId, projectId };
        }
      }
      const notes = { ...previous.notes };
      const archived = notes[workspaceId];
      delete notes[workspaceId];
      return {
        workspaces: previous.workspaces
          .filter((group) => group !== source)
          .map((group) =>
            group === target ? { ...group, projects: [...group.projects, project] } : group,
          ),
        assignments,
        notes,
        archives: archived?.length
          ? { ...previous.archives, [projectId]: { name: source.name, notes: archived } }
          : previous.archives,
      };
    });
    setPending(null);
  }

  function assign(sessionId: string, destination: Destination | null) {
    const reserved = reservations.current.size;
    if (!canAssign(sessionId, destination)) return;
    setState((previous) => {
      if (!canAssignOrganization(previous, sessionId, destination, reserved)) return previous;
      if (destination) {
        const { workspace, project } = resolve(previous.workspaces, destination);
        if (!workspace || (destination.projectId && !project)) return previous;
      }
      const assignments = { ...previous.assignments };
      if (destination) assignments[sessionId] = destination;
      else delete assignments[sessionId];
      return { ...previous, assignments };
    });
    if (sessionId === currentId) setPending(null);
  }

  function canAssign(sessionId: string, destination: Destination | null) {
    return canAssignOrganization(state, sessionId, destination, reservedAssignments);
  }

  function reserveDraftAssignment() {
    if (!draftOwnerId) return () => {};
    const { workspaces, assignments } = latestState.current;
    if (
      reservations.current.has(draftOwnerId) ||
      !organizationCapacity(workspaces, assignments, reservations.current.size).assignments ||
      !locateDraft(workspaces, draftOwnerId)
    )
      return false;
    reservations.current.add(draftOwnerId);
    setReservedAssignments(reservations.current.size);
    return () => {
      reservations.current.delete(draftOwnerId);
      setReservedAssignments(reservations.current.size);
    };
  }

  function canRemoveGroup(destination: Destination) {
    return (
      !groupOwnerIds(state.workspaces, destination).some((ownerId) =>
        reservations.current.has(ownerId),
      ) &&
      !(
        selected &&
        workspace?.id === destination.workspaceId &&
        (!destination.projectId || project?.id === destination.projectId)
      )
    );
  }

  function removeGroup(destination: Destination) {
    if (!canRemoveGroup(destination)) return;
    setState((previous) => removeOrganizationGroup(previous, destination));
    if (draftOwnerId && groupOwnerIds(state.workspaces, destination).includes(draftOwnerId))
      setDraftOwnerId(null);
  }

  function created(sessionId: string, transferAttachment: boolean) {
    if (draftOwnerId) {
      const previous = latestState.current;
      const destination = locateDraft(previous.workspaces, draftOwnerId);
      const reserved = reservations.current.size - Number(reservations.current.has(draftOwnerId));
      if (!destination || !canAssignOrganization(previous, sessionId, destination, reserved))
        return false;
      setState((previous) => {
        const destination = locateDraft(previous.workspaces, draftOwnerId);
        if (!destination) return previous;
        if (!canAssignOrganization(previous, sessionId, destination, reserved)) return previous;
        return {
          ...previous,
          assignments: { ...previous.assignments, [sessionId]: destination },
        };
      });
    }
    if (transferAttachment && location) {
      const nextScope = JSON.stringify([sessionId, location]);
      setPending((previous) =>
        previous?.scope === scope ? { ...previous, scope: nextScope } : previous,
      );
    }
    return true;
  }

  function saveNote(title: string, text: string, source: string) {
    if (!workspace) return;
    const note = { id: crypto.randomUUID(), title, text, source };
    setState((previous) => ({
      ...previous,
      notes: { ...previous.notes, [workspace.id]: [...(previous.notes[workspace.id] ?? []), note] },
    }));
  }

  return {
    workspaces: state.workspaces,
    assignments: state.assignments,
    capacity,
    canAssign,
    canRemoveGroup,
    removeGroup,
    reserveDraftAssignment,
    hasPendingAssignments: reservedAssignments > 0,
    removedArchives: Object.entries(state.archives).flatMap(([id, archive]) =>
      locateDraft(state.workspaces, id) ? [] : [{ id, ...archive }],
    ),
    saved: {
      workspaces: state.workspaces.map(({ id, name, projects }) => ({
        id,
        name,
        projects: projects.map(({ id, name }) => ({ id, name })),
      })),
      assignments: Object.entries(state.assignments).flatMap(([sessionId, destination]) =>
        destination ? [{ sessionId, ...destination }] : [],
      ),
    },
    restore: ({ workspaces, assignments }: SavedOrganization) => {
      setDraftOwnerId((ownerId) => (locateDraft(workspaces, ownerId) ? ownerId : null));
      setState((previous) => ({
        ...replaceOrganizationWorkspaces(
          previous,
          workspaces.map(({ id, name, projects }) => ({
            id,
            name,
            projects: projects.map((project) => ({ ...project, directory: 'local' })),
          })),
        ),
        assignments: Object.fromEntries(
          assignments.map(({ sessionId, ...destination }) => [sessionId, destination]),
        ),
      }));
    },
    workspaceName: workspace?.name ?? '',
    projectName: project?.name ?? '',
    path: [workspace?.name, project?.name].filter(Boolean).join(' / '),
    location,
    scope,
    draftKey: 'draft:' + (draftOwnerId ?? ''),
    createWorkspace,
    createProject,
    rename,
    promote,
    assign,
    created,
    workspaceForSend: (sessionId: string) => {
      const { assignments, workspaces } = latestState.current;
      const destination = Object.hasOwn(assignments, sessionId)
        ? assignments[sessionId]
        : currentId
          ? null
          : locateDraft(workspaces, draftOwnerId);
      return destination?.workspaceId;
    },
    setDraftLocation: (destination: Destination | null) => {
      setDraftOwnerId(destination?.projectId ?? destination?.workspaceId ?? null);
      setPending(null);
    },
    memoryOpen,
    openMemory: () => setMemoryOpen(true),
    closeMemory: () => setMemoryOpen(false),
    notes: workspace ? (state.notes[workspace.id] ?? []) : [],
    archive: project ? state.archives[project.id] : undefined,
    saveNote,
    selectedNote: selected?.note,
    attach: (note: MemoryNote) => {
      if (workspace) {
        setPending({
          scope,
          note,
          attachment: {
            workspaceId: workspace.id,
            text: `工作区参考资料（由用户选择附加）\n${note.title}\n来源：${note.source}\n${note.text}`,
          },
        });
      }
    },
    attachment: selected?.attachment,
    clearAttachment: (attachment = selected?.attachment) =>
      setPending((current) => (current?.attachment === attachment ? null : current)),
  };
}

export type Organization = ReturnType<typeof useOrganization>;
