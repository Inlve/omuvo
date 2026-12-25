import assert from 'node:assert/strict';
import test from 'node:test';
import { RequestError } from '@omuvo/client';
import { conflictMessages, continuationConflicts, describeError } from '../src/errorMessages.ts';

test('describeError maps conflict reasons and prefers continuation overrides', () => {
  const staleRevision = new RequestError('raw', 'conflict', 'stale_revision');
  assert.equal(describeError(staleRevision), conflictMessages.stale_revision);
  assert.equal(describeError(staleRevision, true), continuationConflicts.stale_revision);

  const staleTurn = new RequestError('raw', 'conflict', 'stale_turn');
  assert.equal(describeError(staleTurn), conflictMessages.stale_turn);
  assert.equal(describeError(staleTurn, true), continuationConflicts.stale_turn);

  const busy = new RequestError('raw', 'conflict', 'session_busy');
  assert.equal(describeError(busy), conflictMessages.session_busy);
  assert.equal(describeError(busy, true), continuationConflicts.session_busy);
});

test('describeError falls back to error message or generic failure text', () => {
  assert.equal(
    describeError(new RequestError('custom server error', 'conflict', 'workspace_missing')),
    'custom server error',
  );
  assert.equal(describeError(new Error('network error')), 'network error');
  assert.equal(describeError('unexpected'), '操作失败');
});
