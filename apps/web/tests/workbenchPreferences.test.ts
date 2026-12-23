import assert from 'node:assert/strict';
import test from 'node:test';
import {
  decodeControlMessage,
  MAX_SAVED_ASSIGNMENTS,
  MAX_SAVED_DRAFTS,
  MAX_SAVED_OFFSET,
  MAX_SAVED_POSITIONS,
  MAX_SAVED_PROJECTS,
  MAX_SAVED_WORKSPACES,
  MAX_WORKBENCH_STATE_BYTES,
} from '@omuvo/protocol/v1';
import type { WorkbenchState } from '@omuvo/protocol/v1';
import {
  defaultLayout,
  defaultSidebar,
  normalizeLayoutWidth,
  adoptReadingPositions,
  reconcileSave,
  rememberPosition,
  removesProtectedOwners,
  withSavedDrafts,
  workbenchCapacityIssue,
  type Preferences,
  type ReadingPositions,
} from '../src/workbenchPreferences.ts';

const preferences: Preferences = {
  workspaces: [],
  assignments: [],
  positions: [],
  layout: { ...defaultLayout, ...defaultSidebar, sendShortcut: 'enter' },
};

test('fractional layout widths are rounded and clamped before a workbench save', () => {
  const sidebarWidth = normalizeLayoutWidth('sidebarWidth', defaultLayout.sidebarWidth + 0.5);
  const readingWidth = normalizeLayoutWidth('readingWidth', defaultLayout.readingWidth + 0.5);
  assert.equal(sidebarWidth, 293);
  assert.equal(readingWidth, 777);
  assert.equal(normalizeLayoutWidth('sidebarWidth', 209.2), 210);
  assert.equal(normalizeLayoutWidth('sidebarWidth', 400.8), 400);
  assert.equal(normalizeLayoutWidth('readingWidth', 539.2), 540);
  assert.equal(normalizeLayoutWidth('readingWidth', 960.8), 960);
  const request = {
    kind: 'request',
    requestId: 'resize',
    method: 'Workbench.save',
    params: {
      expectedRevision: 'current',
      state: { ...preferences, layout: { ...preferences.layout, sidebarWidth, readingWidth } },
    },
  };
  assert.deepEqual(
    decodeControlMessage(new TextEncoder().encode(JSON.stringify(request))),
    request,
  );
});

test('remote group removal only blocks adoption when it would strand a protected owner', () => {
  const previous = [{ id: 'work', name: 'Work', projects: [{ id: 'project', name: 'Project' }] }];
  const protectedProject = (ownerId: string) => ownerId === 'project';
  assert.equal(removesProtectedOwners(previous, [], protectedProject), true);
  assert.equal(
    removesProtectedOwners(previous, [], () => false),
    false,
  );
  const moved = [{ id: 'new', name: 'New', projects: previous[0].projects }];
  assert.equal(removesProtectedOwners(previous, moved, protectedProject), false);
  assert.equal(
    removesProtectedOwners(previous, moved, (ownerId) => ownerId === 'work'),
    true,
  );
});

test('checks each shared workbench count and allows the inclusive boundary', () => {
  const workspace = { id: 'workspace', name: 'Workspace', projects: [] };
  const counts = [
    [
      'workspaces',
      MAX_SAVED_WORKSPACES,
      (count: number) => ({
        ...preferences,
        workspaces: Array.from({ length: count }, (_, index) => ({
          ...workspace,
          id: String(index),
        })),
      }),
    ],
    [
      'projects',
      MAX_SAVED_PROJECTS,
      (count: number) => ({
        ...preferences,
        workspaces: [
          {
            ...workspace,
            projects: Array.from({ length: count }, (_, index) => ({
              id: String(index),
              name: 'Project',
            })),
          },
        ],
      }),
    ],
    [
      'assignments',
      MAX_SAVED_ASSIGNMENTS,
      (count: number) => ({
        ...preferences,
        workspaces: [workspace],
        assignments: Array.from({ length: count }, (_, index) => ({
          sessionId: String(index),
          workspaceId: workspace.id,
        })),
      }),
    ],
    [
      'positions',
      MAX_SAVED_POSITIONS,
      (count: number) => ({
        ...preferences,
        positions: Array.from({ length: count }, (_, index) => ({
          sessionId: String(index),
          itemId: 'entry',
          offset: 0,
        })),
      }),
    ],
    [
      'drafts',
      MAX_SAVED_DRAFTS,
      (count: number) => ({
        ...preferences,
        drafts: Array.from({ length: count }, (_, index) => ({
          sessionId: String(index),
          text: 'draft',
        })),
      }),
    ],
  ] as const;
  for (const [issue, limit, project] of counts) {
    assert.equal(workbenchCapacityIssue(project(limit)), undefined);
    assert.equal(workbenchCapacityIssue(project(limit + 1)), issue);
  }
});

test('bounds serialized UTF-8 content and can delete saved drafts without changing known preferences', () => {
  const drafts = Array.from({ length: 5 }, (_, index) => ({ sessionId: String(index), text: '' }));
  const empty = withSavedDrafts(preferences, drafts);
  const free = MAX_WORKBENCH_STATE_BYTES - new TextEncoder().encode(JSON.stringify(empty)).length;
  for (const draft of drafts) draft.text = '界'.repeat(Math.floor(free / 15));
  drafts[0].text += 'x'.repeat(free % 15);
  assert.equal(workbenchCapacityIssue(empty), undefined);
  drafts[0].text += 'x';
  assert.equal(workbenchCapacityIssue(empty), 'bytes');
  const reduced = withSavedDrafts(empty, undefined);
  assert.deepEqual(reduced, preferences);
  assert.equal(workbenchCapacityIssue(reduced), undefined);
  assert.equal(workbenchCapacityIssue(undefined), undefined);
});

test('a lost save response is reconciled against Runtime state without replay', () => {
  const state = withSavedDrafts(preferences, []);
  const reordered: WorkbenchState = {
    drafts: [],
    layout: preferences.layout,
    positions: [],
    assignments: [],
    workspaces: [],
  };
  assert.equal(
    reconcileSave({ revision: 'new', state: reordered }, { revision: 'base', state }),
    'observed',
  );
  assert.equal(
    reconcileSave({ revision: 'base', state: preferences }, { revision: 'base', state }),
    'unchanged',
  );
  assert.equal(
    reconcileSave({ revision: 'new', state: preferences }, { revision: 'base', state }),
    'conflict',
  );
  assert.equal(reconcileSave({ revision: 'clear' }, { revision: 'base' }), 'observed');
});

test('only bounded, distinct reading positions are projected', () => {
  const positions = Array.from({ length: MAX_SAVED_POSITIONS }, (_, index) => ({
    sessionId: String(index),
    itemId: 'first',
    offset: 0,
  }));
  assert.equal(rememberPosition(positions, '0', 'first', 0.1), positions);
  const updated = rememberPosition(positions, '0', 'second', 1.6);
  assert.equal(updated.length, MAX_SAVED_POSITIONS);
  assert.deepEqual(updated.at(-1), { sessionId: '0', itemId: 'second', offset: 2 });
  const added = rememberPosition(updated, 'new', 'first', -(MAX_SAVED_OFFSET + 2));
  assert.equal(added.length, MAX_SAVED_POSITIONS);
  assert.equal(added[0].sessionId, '2');
  assert.equal(added.at(-1)?.offset, -MAX_SAVED_OFFSET);
  assert.equal(rememberPosition(added, 'new').length, MAX_SAVED_POSITIONS - 1);
});

test('remote positions replace or clear inactive anchors while preserving the active view', () => {
  const positions = [
    { sessionId: 'active', itemId: 'active-item', offset: -2 },
    { sessionId: 'changed', itemId: 'old', offset: 1 },
    { sessionId: 'removed', itemId: 'old', offset: 4 },
  ];
  const cache: ReadingPositions = new Map(
    positions.map(({ sessionId, itemId, offset }) => [
      sessionId,
      { follow: false, itemId, offset },
    ]),
  );
  const active = cache.get('active');
  adoptReadingPositions(
    cache,
    positions,
    [
      { sessionId: 'active', itemId: 'remote-active-item', offset: 3 },
      { sessionId: 'changed', itemId: 'new', offset: -7 },
    ],
    'active',
    false,
  );
  assert.equal(cache.get('active'), active);
  assert.deepEqual(cache.get('changed'), { follow: false, itemId: 'new', offset: -7 });
  assert.equal(cache.has('removed'), false);
});

test('only initial adoption can supply a reading anchor to an active untouched session', () => {
  const cache: ReadingPositions = new Map();
  const incoming = [{ sessionId: 'active', itemId: 'archived', offset: -6 }];
  assert.equal(adoptReadingPositions(cache, [], incoming, 'active', false), undefined);
  assert.equal(cache.has('active'), false);
  const initial = adoptReadingPositions(cache, [], incoming, 'active', true);
  assert.equal(initial?.sessionId, 'active');
  assert.equal(initial.position, cache.get('active'));
  cache.set('active', { follow: true, offset: 0 });
  assert.equal(adoptReadingPositions(cache, [], incoming, 'active', true), undefined);
  assert.deepEqual(cache.get('active'), { follow: true, offset: 0 });
});
