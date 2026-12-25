import assert from 'node:assert/strict';
import { test } from 'node:test';
import { MAX_CONTROL_MESSAGE_BYTES, type SessionSnapshot } from '@omuvo/protocol/v1';

import { applyChanges, validSnapshot } from '../src/session.ts';

const encoder = new TextEncoder();

function baseSnapshot(text = 'hello'): SessionSnapshot {
  return {
    session: {
      sessionId: 'sess-1',
      profileId: 'codex',
      agentKind: 'codex',
      title: 'Test',
      archived: false,
    },
    revision: 'rev-1',
    turn: {
      turnId: 'turn-1',
      status: 'running',
    },
    interactions: [],
    timeline: {
      earlier: 'none',
      items: [
        {
          kind: 'assistant',
          itemId: 'item-1',
          turnId: 'turn-1',
          text,
          status: 'streaming',
          truncated: false,
        },
      ],
    },
  };
}

test('incremental item_text_appended byte tracking matches serialized UTF-8 size', () => {
  const initial = baseSnapshot();
  assert.equal(validSnapshot(initial, 'sess-1'), true);

  const step1 = applyChanges(initial, [
    {
      kind: 'item_text_appended',
      itemId: 'item-1',
      text: ' "quote" \\\n\t你好🚀',
      truncated: false,
    },
  ]);
  assert.ok(step1);
  assert.equal(
    encoder.encode(JSON.stringify(step1)).byteLength,
    encoder.encode(JSON.stringify(initial)).byteLength +
      encoder.encode(JSON.stringify(' "quote" \\\n\t你好🚀')).byteLength -
      2,
  );

  const step2 = applyChanges(step1, [
    {
      kind: 'item_text_appended',
      itemId: 'item-1',
      text: '!',
      truncated: true,
    },
  ]);
  assert.ok(step2);
  const exactStep2 = encoder.encode(JSON.stringify(step2)).byteLength;
  assert.ok(exactStep2 <= MAX_CONTROL_MESSAGE_BYTES);

  const room = MAX_CONTROL_MESSAGE_BYTES - exactStep2;
  const exactFit = applyChanges(step2, [
    {
      kind: 'item_text_appended',
      itemId: 'item-1',
      text: 'a'.repeat(room),
      truncated: true,
    },
  ]);
  assert.ok(exactFit);
  assert.equal(encoder.encode(JSON.stringify(exactFit)).byteLength, MAX_CONTROL_MESSAGE_BYTES);

  const overflow = applyChanges(step2, [
    {
      kind: 'item_text_appended',
      itemId: 'item-1',
      text: 'a'.repeat(room + 1),
      truncated: true,
    },
  ]);
  assert.equal(overflow, undefined);
});
