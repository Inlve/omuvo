import assert from 'node:assert/strict';
import { test } from 'node:test';
import { SessionActivityTracker } from '../src/activity.ts';
import type { SessionActivity } from '@omuvo/protocol/v1';

test('initial history stays read, disconnected activity awaits confirmation, and newer observations clear old unread results', () => {
  const tracker = new SessionActivityTracker();
  const running: SessionActivity = { sessionId: 'session', turnId: 'first', status: 'running' };
  const completed: SessionActivity = { ...running, status: 'completed' };
  assert.equal(tracker.update([completed], true).size, 0);
  assert.deepEqual(tracker.update([running], true).get('session'), {
    kind: 'running',
    unread: false,
  });
  assert.deepEqual(tracker.update(undefined, false).get('session'), {
    kind: 'pending',
    unread: false,
  });
  assert.deepEqual(tracker.update([completed], true).get('session'), { unread: true });
  const next: SessionActivity = { ...running, turnId: 'second', attention: 'approval' };
  assert.deepEqual(tracker.update([next], true).get('session'), { kind: 'approval', unread: true });
  assert.equal(tracker.read('session', 'first', 'completed'), undefined);
  assert.deepEqual(tracker.read('session', 'second', 'running')?.get('session'), {
    kind: 'approval',
    unread: false,
  });
  assert.equal(tracker.update(undefined, true).size, 0);
});

test('authoritative activity removal and legacy reconnect clear stale unread marks', () => {
  const tracker = new SessionActivityTracker();
  const first: SessionActivity = { sessionId: 'first', turnId: 'turn-1', status: 'running' };
  const second: SessionActivity = { sessionId: 'second', turnId: 'turn-2', status: 'running' };
  const firstResult = { ...first, status: 'completed' } as const;
  const secondResult = { ...second, status: 'failed' } as const;
  tracker.update([first, second], true);
  tracker.update([firstResult, secondResult], true);
  assert.equal(tracker.update(undefined, false).get('first')?.unread, true);
  const remaining = tracker.update([secondResult], true);
  assert.equal(remaining.has('first'), false);
  assert.equal(remaining.get('second')?.unread, true);
  assert.equal(tracker.update(undefined, true).size, 0);
  assert.equal(tracker.update([firstResult, secondResult], true).get('second')?.unread, false);
});
