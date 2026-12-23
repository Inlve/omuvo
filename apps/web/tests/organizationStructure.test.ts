import assert from 'node:assert/strict';
import test from 'node:test';
import {
  MAX_SAVED_ASSIGNMENTS,
  MAX_SAVED_PROJECTS,
  MAX_SAVED_WORKSPACES,
} from '@omuvo/protocol/v1';
import {
  type OrganizationState,
  type Project,
  canAssignOrganization,
  groupOwnerIds,
  organizationCapacity,
  removeOrganizationGroup,
  replaceOrganizationWorkspaces,
} from '../src/organizationStructure.ts';

test('organization counts cap new groups and assignments while allowing existing assignments to move', () => {
  const projects = Array.from({ length: MAX_SAVED_PROJECTS }, (_, index): Project => ({
    id: `project-${index}`,
    name: `Project ${index}`,
    directory: 'local',
  }));
  const workspaces = Array.from({ length: MAX_SAVED_WORKSPACES }, (_, index) => ({
    id: `workspace-${index}`,
    name: `Workspace ${index}`,
    projects: index === 0 ? projects.slice(0, 1) : index === 1 ? projects.slice(1) : [],
  }));
  const destination = { workspaceId: 'workspace-0' };
  const assignments = Object.fromEntries(
    Array.from({ length: MAX_SAVED_ASSIGNMENTS }, (_, index) => [`session-${index}`, destination]),
  );
  assert.deepEqual(organizationCapacity(workspaces, assignments), {
    workspaces: false,
    projects: false,
    assignments: false,
  });
  const state = { workspaces, assignments };
  assert.equal(canAssignOrganization(state, 'new-session', destination, 0), false);
  assert.equal(canAssignOrganization(state, 'session-0', { workspaceId: 'workspace-1' }, 0), true);
  assert.equal(canAssignOrganization(state, 'session-0', null, 0), true);

  delete assignments['session-0'];
  workspaces[1].projects.pop();
  workspaces.pop();
  assert.deepEqual(organizationCapacity(workspaces, assignments), {
    workspaces: true,
    projects: true,
    assignments: true,
  });
  assert.equal(canAssignOrganization(state, 'new-session', destination, 0), true);
  assert.equal(canAssignOrganization(state, 'new-session', destination, 1), false);
});

test('removing a group drops only its assignments and retains workspace notes and project archives', () => {
  const note = { id: 'note', title: 'Note', text: 'Workspace note', source: 'Workspace' };
  const archived = {
    id: 'archived',
    title: 'Archived',
    text: 'Project archive',
    source: 'Project',
  };
  const state: OrganizationState = {
    workspaces: [
      {
        id: 'workspace',
        name: 'Workspace',
        projects: [{ id: 'project', name: 'Project', directory: 'local' }],
      },
      { id: 'other', name: 'Other', projects: [] },
    ],
    assignments: {
      workspaceSession: { workspaceId: 'workspace' },
      projectSession: { workspaceId: 'workspace', projectId: 'project' },
      otherSession: { workspaceId: 'other' },
    },
    notes: { workspace: [note] },
    archives: { project: { name: 'Project', notes: [archived] } },
  };
  assert.deepEqual(groupOwnerIds(state.workspaces, { workspaceId: 'workspace' }), [
    'workspace',
    'project',
  ]);

  const removedProject = removeOrganizationGroup(state, {
    workspaceId: 'workspace',
    projectId: 'project',
  });
  assert.deepEqual(Object.keys(removedProject.assignments), ['workspaceSession', 'otherSession']);
  assert.deepEqual(removedProject.archives.project.notes, [archived]);
  assert.deepEqual(removedProject.notes.workspace, [note]);

  const removedWorkspace = removeOrganizationGroup(state, { workspaceId: 'workspace' });
  assert.deepEqual(Object.keys(removedWorkspace.assignments), ['otherSession']);
  assert.deepEqual(removedWorkspace.archives.workspace.notes, [note]);
  assert.deepEqual(removedWorkspace.archives.project.notes, [archived]);
  assert.equal(removedWorkspace.notes.workspace, undefined);

  const remotelyRemoved = replaceOrganizationWorkspaces(state, [state.workspaces[1]]);
  assert.deepEqual(remotelyRemoved.archives, removedWorkspace.archives);
  const remotelyRestored = replaceOrganizationWorkspaces(remotelyRemoved, state.workspaces);
  assert.deepEqual(remotelyRestored.notes, state.notes);
  assert.deepEqual(remotelyRestored.archives, state.archives);
});
