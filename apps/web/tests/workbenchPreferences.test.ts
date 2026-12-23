import assert from 'node:assert/strict';
import test from 'node:test';
import { MAX_SAVED_OFFSET, MAX_SAVED_POSITIONS } from '@omuvo/protocol/v1';
import type { WorkbenchState } from '@omuvo/protocol/v1';
import {
  defaultLayout,
  defaultSidebar,
  adoptReadingPositions,
  reconcileSave,
  rememberPosition,
  withSavedDrafts,
  type Preferences,
  type ReadingPositions,
} from '../src/workbenchPreferences.ts';

const preferences: Preferences = {
  workspaces: [],
  assignments: [],
  positions: [],
  layout: { ...defaultLayout, ...defaultSidebar, sendShortcut: 'enter' },
};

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
