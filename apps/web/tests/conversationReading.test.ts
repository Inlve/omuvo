import assert from 'node:assert/strict';
import test from 'node:test';
import {
  MAX_HISTORY_PAGE_BYTES,
  MAX_HISTORY_PAGE_ITEMS,
  type TimelineItem,
  type Turn,
  type TurnStatus,
} from '@omuvo/protocol/v1';
import {
  emptyReading,
  extendHistory,
  findTimelineItems,
  finishedWithoutReply,
  MAX_READING_PAGES,
  prependHistory,
  quoteMessage,
  reconcileReading,
  type ReadingState,
} from '../src/conversationReading.ts';

function message(itemId: string, text = itemId): Extract<TimelineItem, { kind: 'assistant' }> {
  return { kind: 'assistant', itemId, turnId: 'turn', status: 'completed', truncated: false, text };
}

test('older pages preserve order and newer copies of overlapping entries', () => {
  const live = [message('middle', 'newest copy'), message('latest')];
  const previous = [message('beginning'), message('middle')];
  assert.deepEqual(prependHistory(live, previous), [previous[0], ...live]);
  assert.deepEqual(
    extendHistory(
      { items: previous, earlier: 'omitted', pages: 1 },
      { items: [], earlier: 'unknown' },
    ),
    { items: previous, earlier: 'unknown', pages: 2, exhausted: true },
  );
});

function reading(live: TimelineItem[], older = [message('older')]): ReadingState {
  const state = emptyReading({
    sessionId: 'session',
    live,
    earlier: 'omitted',
    access: 'available',
  });
  return { ...state, window: extendHistory(state.window, { items: older, earlier: 'none' }) };
}

test('live prefix trim extends the loaded older window without creating a gap', () => {
  const live = [message('first'), message('second'), message('third')];
  const state = reading(live);
  const updated = { ...live[2], truncated: true };
  const input = { ...state, live: [live[1], updated, message('fourth')] };
  const next = reconcileReading(state, input);
  assert.deepEqual(
    next.window.items.map(({ itemId }) => itemId),
    ['older', 'first'],
  );
  assert.deepEqual(prependHistory(input.live, next.window.items), [
    ...next.window.items,
    ...input.live,
  ]);
  assert.equal(next.window.earlier, 'none');
  assert.equal(next.window.pages, 1);
  assert.notEqual(next.requestKey, state.requestKey);
});

test('a same-snapshot reconnect retains loaded history and invalidates an in-flight page', () => {
  const state = { ...reading([message('live')]), loading: true };
  const paused = reconcileReading(state, { ...state, access: 'paused' });
  const resumed = reconcileReading(paused, { ...paused, access: 'available' });
  assert.equal(paused.window, state.window);
  assert.equal(resumed.window, state.window);
  assert.equal(paused.loading, false);
  assert.notEqual(paused.requestKey, state.requestKey);
  assert.notEqual(resumed.requestKey, paused.requestKey);
});

test('a trim preserves a completed prefix even before an older page was fetched', () => {
  const first = message('first');
  const second = message('second');
  const state = emptyReading({
    sessionId: 'session',
    live: [first, second],
    earlier: 'none',
    access: 'available',
  });
  const next = reconcileReading(state, { ...state, live: [second], earlier: 'omitted' });
  assert.deepEqual(next.window, { items: [first], earlier: 'none', pages: 0 });
});

test('reset, revocation, session switch, and a gap discard old pages', () => {
  const live = [message('first'), message('second'), message('third'), message('fourth')];
  const state = reading(live);
  for (const input of [
    { ...state, live: live.map((item) => ({ ...item })) },
    { ...state, live: [message('replacement')] },
    { ...state, live: [live[0], live[2]] },
    { ...state, live: [live[1], live[2], live[3], live[0]] },
    { ...state, live: [] },
    { ...state, access: 'unavailable' as const },
    { ...state, sessionId: 'other' },
  ]) {
    const next = reconcileReading(state, input);
    assert.deepEqual(next.window.items, []);
    assert.notEqual(next.requestKey, state.requestKey);
  }
});

test('a trimmed streaming item invalidates cached history around the gap', () => {
  const retained = message('retained');
  const state = reading([{ ...message('partial'), status: 'streaming' }, retained]);
  const next = reconcileReading(state, { ...state, live: [retained] });
  assert.deepEqual(next.window.items, []);
  assert.equal(next.window.earlier, 'omitted');
});

test('the retained prefix stays contiguous under item and byte budgets', () => {
  const itemLimit = MAX_HISTORY_PAGE_ITEMS * MAX_READING_PAGES;
  const previous = Array.from({ length: itemLimit }, (_, index) => message('item-' + index));
  const live = [message('first'), message('second')];
  const state = reading(live, previous);
  const bounded = reconcileReading(state, { ...state, live: live.slice(1) });
  assert.deepEqual(bounded.window.items, [...previous.slice(1), live[0]]);
  assert.equal(bounded.window.earlier, 'omitted');
  assert.equal(bounded.window.atCapacity, true);

  const large = '字'.repeat(Math.floor(MAX_HISTORY_PAGE_BYTES / 6));
  const largeItems = Array.from({ length: 10 }, (_, index) => message('large-' + index, large));
  const byBytes = reading(live, largeItems);
  const actual = byBytes.window.items;
  assert.ok(actual.length > 0 && actual.length < largeItems.length);
  assert.deepEqual(actual, largeItems.slice(-actual.length));
  assert.ok(
    Buffer.byteLength(JSON.stringify(actual)) <= MAX_HISTORY_PAGE_BYTES * MAX_READING_PAGES,
  );
  assert.equal(byBytes.window.atCapacity, true);
});

test('find is case independent and only searches displayable fields in loaded entries', () => {
  const live = message('private-item-id', 'Unicode 中文 output');
  const plan: TimelineItem = {
    kind: 'plan',
    itemId: 'plan',
    turnId: 'turn',
    status: 'completed',
    truncated: false,
    text: '',
    steps: [{ text: 'output next step', status: 'pending' }],
  };
  assert.deepEqual(findTimelineItems([live, plan], ' OUTPUT '), [live, plan]);
  assert.deepEqual(findTimelineItems([live, plan], '中文'), [live]);
  assert.deepEqual(findTimelineItems([live, plan], 'private-item-id'), []);
  assert.deepEqual(findTimelineItems([live, plan], '   '), []);
});

test('quote appends Markdown to the existing draft and preserves multiline text', () => {
  assert.equal(quoteMessage('draft  ', 'first\n\nthird'), 'draft  \n\n> first\n> \n> third\n\n');
  assert.equal(quoteMessage('', 'text'), '> text\n\n');
});

const turn: Turn = { turnId: 'current', status: 'completed' };
const reply: TimelineItem = { ...message('reply', 'Reply'), turnId: turn.turnId };
const prompt: TimelineItem = { ...reply, itemId: 'prompt', kind: 'user', text: 'Prompt' };

test('a completed user-only turn gets the empty reply notice independently of earlier output', () => {
  assert.equal(finishedWithoutReply(turn, [prompt], 0), true);
  assert.equal(finishedWithoutReply(turn, [{ ...reply, turnId: 'earlier' }, prompt], 0), true);
  assert.equal(finishedWithoutReply(turn, [{ ...prompt, turnId: 'earlier' }], 0), false);
  assert.equal(finishedWithoutReply(turn, [], 0), false);
});

test('the notice stays hidden before completion and while an interaction is open', () => {
  const statuses: TurnStatus[] = [
    'starting',
    'running',
    'stopping',
    'stopped',
    'failed',
    'unknown',
  ];
  for (const status of statuses)
    assert.equal(finishedWithoutReply({ ...turn, status }, [prompt], 0), false, status);
  assert.equal(finishedWithoutReply(undefined, [prompt], 0), false);
  assert.equal(finishedWithoutReply(turn, [prompt], 1), false);
});

test('assistant replies, visible activity, and tool output suppress the notice', () => {
  const otherItems: TimelineItem[] = [
    reply,
    { ...reply, text: '', truncated: true },
    { ...reply, kind: 'reasoning_summary' },
    { ...reply, kind: 'tool', title: 'Read', toolKind: 'read' },
  ];
  for (const item of otherItems)
    assert.equal(finishedWithoutReply(turn, [prompt, item], 0), false, item.kind);
});
