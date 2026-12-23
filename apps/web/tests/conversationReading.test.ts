import assert from 'node:assert/strict';
import test from 'node:test';
import type { TimelineItem } from '@omuvo/protocol/v1';
import {
  extendHistory,
  findTimelineItems,
  prependHistory,
  quoteMessage,
} from '../src/conversationReading.ts';

function message(itemId: string, text = itemId): TimelineItem {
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
