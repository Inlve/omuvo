import {
  MAX_SAVED_ASSIGNMENTS,
  MAX_SAVED_PROJECTS,
  MAX_SAVED_WORKSPACES,
} from '@omuvo/protocol/v1';

export interface Destination {
  workspaceId: string;
  projectId?: string;
}

export interface Project {
  id: string;
  name: string;
  directory: 'local';
}

export interface Workspace {
  id: string;
  name: string;
  projects: Project[];
}

export interface MemoryNote {
  id: string;
  title: string;
  text: string;
  source: string;
}

export interface OrganizationState {
  workspaces: Workspace[];
  assignments: Record<string, Destination | null>;
  notes: Record<string, MemoryNote[]>;
  archives: Record<string, { name: string; notes: MemoryNote[] }>;
}

export function organizationCapacity(
  workspaces: readonly Workspace[],
  assignments: OrganizationState['assignments'],
  reserved = 0,
) {
  return {
    workspaces: workspaces.length < MAX_SAVED_WORKSPACES,
    projects:
      workspaces.reduce((count, workspace) => count + workspace.projects.length, 0) <
      MAX_SAVED_PROJECTS,
    assignments:
      Object.values(assignments).filter(Boolean).length + reserved < MAX_SAVED_ASSIGNMENTS,
  };
}

export function groupOwnerIds(workspaces: readonly Workspace[], destination: Destination) {
  const workspace = workspaces.find(({ id }) => id === destination.workspaceId);
  if (destination.projectId) return [destination.projectId];
  return [destination.workspaceId, ...(workspace?.projects.map(({ id }) => id) ?? [])];
}

export function canAssignOrganization(
  state: Pick<OrganizationState, 'workspaces' | 'assignments'>,
  sessionId: string,
  destination: Destination | null,
  reserved: number,
) {
  return (
    !destination ||
    Boolean(state.assignments[sessionId]) ||
    organizationCapacity(state.workspaces, state.assignments, reserved).assignments
  );
}

export function replaceOrganizationWorkspaces(
  previous: OrganizationState,
  workspaces: Workspace[],
): OrganizationState {
  const notes = { ...previous.notes };
  const archives = { ...previous.archives };
  const nextIds = new Set(workspaces.map(({ id }) => id));
  for (const { id, name } of previous.workspaces) {
    const previousNotes = notes[id];
    if (!nextIds.has(id) && previousNotes?.length) {
      archives[id] = { name, notes: [...(archives[id]?.notes ?? []), ...previousNotes] };
      delete notes[id];
    }
  }
  for (const { id } of workspaces) {
    const archive = archives[id];
    if (archive) {
      notes[id] = [...(notes[id] ?? []), ...archive.notes];
      delete archives[id];
    }
  }
  return { ...previous, workspaces, notes, archives };
}

export function removeOrganizationGroup(
  state: OrganizationState,
  destination: Destination,
): OrganizationState {
  const { workspaceId, projectId } = destination;
  const workspace = state.workspaces.find(({ id }) => id === workspaceId);
  if (!workspace || (projectId && !workspace.projects.some(({ id }) => id === projectId)))
    return state;

  const assignments = Object.fromEntries(
    Object.entries(state.assignments).filter(
      ([, value]) =>
        value?.workspaceId !== workspaceId || (projectId && value.projectId !== projectId),
    ),
  );
  if (projectId) {
    return {
      ...state,
      assignments,
      workspaces: state.workspaces.map((group) =>
        group === workspace
          ? { ...group, projects: group.projects.filter(({ id }) => id !== projectId) }
          : group,
      ),
    };
  }
  return {
    ...replaceOrganizationWorkspaces(
      state,
      state.workspaces.filter((group) => group !== workspace),
    ),
    assignments,
  };
}
