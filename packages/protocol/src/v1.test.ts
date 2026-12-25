import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { Buffer } from 'node:buffer';
import {
  decodeControlMessage,
  decodeControlText,
  MAX_CONTROL_MESSAGE_BYTES,
  MAX_HISTORY_PAGE_BYTES,
  MAX_HISTORY_PAGE_ITEMS,
  MAX_IMAGE_BYTES,
  MAX_PROMPT_BYTES,
} from './v1.ts';

interface FixtureBase {
  name: string;
  valid: boolean;
  padToBytes?: number;
  code?: string;
}

type Fixture = FixtureBase & ({ wire: string } | { hex: string });

for (const filename of ['examples.json', 'boundaries.json']) {
  const fixtures: Fixture[] = JSON.parse(
    readFileSync(new URL('../../contracts/v1/fixtures/' + filename, import.meta.url), 'utf8'),
  );
  for (const fixture of fixtures) {
    test(fixture.name, () => {
      const raw =
        'wire' in fixture ? Buffer.from(fixture.wire, 'utf8') : Buffer.from(fixture.hex, 'hex');
      const bytes =
        fixture.padToBytes === undefined
          ? raw
          : Buffer.concat([raw, Buffer.alloc(fixture.padToBytes - raw.length, ' ')]);
      if (fixture.valid) {
        const message = decodeControlMessage(bytes);
        assert.deepEqual(message, JSON.parse(bytes.toString('utf8')));
        assert.deepEqual(decodeControlMessage(Buffer.from(JSON.stringify(message))), message);
      } else {
        assert.throws(() => decodeControlMessage(bytes), { message: fixture.code });
      }
    });
  }
}

test('history pages enforce item and UTF-8 budgets', () => {
  const item = {
    kind: 'assistant',
    itemId: 'item',
    turnId: 'turn',
    status: 'completed',
    truncated: false,
    text: '',
  };
  const page = (items: (typeof item)[]) =>
    Buffer.from(
      JSON.stringify({
        kind: 'response',
        requestId: 'page',
        result: {
          sessionId: 's',
          beforeItemId: 'anchor',
          timeline: { earlier: 'none', items },
        },
      }),
    );
  const maxItems = Array.from({ length: MAX_HISTORY_PAGE_ITEMS }, (_, index) => ({
    ...item,
    itemId: `item-${index}`,
  }));
  assert.doesNotThrow(() => decodeControlMessage(page(maxItems)));
  assert.throws(() => decodeControlMessage(page([...maxItems, item])), {
    message: 'invalid_request',
  });

  const room = MAX_HISTORY_PAGE_BYTES - Buffer.byteLength(JSON.stringify([item]));
  const text = '终'.repeat(Math.floor(room / 3)) + 'x'.repeat(room % 3);
  assert.doesNotThrow(() => decodeControlMessage(page([{ ...item, text }])));
  assert.throws(() => decodeControlMessage(page([{ ...item, text: text + 'x' }])), {
    message: 'invalid_request',
  });
});

test('image turn budgets apply to decoded image bytes and UTF-8 prompt bytes', () => {
  const text = '字'.repeat(Math.floor(MAX_PROMPT_BYTES / 3)) + 'x'.repeat(MAX_PROMPT_BYTES % 3);
  const request = (length: number, prompt = text) =>
    Buffer.from(
      JSON.stringify({
        kind: 'request',
        method: 'Turn.startImage',
        requestId: 'request',
        operationId: 'image',
        params: {
          sessionId: 'session',
          expectedRevision: 'revision',
          text: prompt,
          pngBase64: Buffer.alloc(length).toString('base64'),
        },
      }),
    );
  assert.doesNotThrow(() => decodeControlMessage(request(MAX_IMAGE_BYTES)));
  assert.throws(() => decodeControlMessage(request(MAX_IMAGE_BYTES + 1)), {
    message: 'invalid_request',
  });
  assert.throws(() => decodeControlMessage(request(MAX_IMAGE_BYTES, text + 'x')), {
    message: 'invalid_request',
  });
});

test('continuing after an unknown turn enforces the UTF-8 prompt budget', () => {
  const text = '字'.repeat(Math.floor(MAX_PROMPT_BYTES / 3)) + 'x'.repeat(MAX_PROMPT_BYTES % 3);
  const request = (prompt: string) =>
    Buffer.from(
      JSON.stringify({
        kind: 'request',
        requestId: 'request',
        operationId: 'continue',
        method: 'Turn.continueAfterUnknown',
        params: {
          sessionId: 'session',
          previousTurnId: 'old-turn',
          expectedRevision: 'rev-1',
          text: prompt,
        },
      }),
    );
  assert.doesNotThrow(() => decodeControlMessage(request(text)));
  assert.throws(() => decodeControlMessage(request(text + 'x')), { message: 'invalid_request' });
});

test('decodeControlText matches decodeControlMessage for hot events and enforces UTF-8 limits', () => {
  const validDelta = {
    kind: 'event',
    event: 'Session.changed',
    subscriptionId: 'sub-1',
    epoch: 'epoch-1',
    seq: '1',
    cursor: 'cur-1',
    data: {
      sessionId: 'sess-1',
      changes: [
        { kind: 'item_text_appended', itemId: 'item-1', text: 'hello 你好', truncated: false },
      ],
    },
  };
  const validActivity = {
    kind: 'event',
    event: 'Session.activity',
    data: { sessionId: 'sess-1', turnId: 'turn-1', status: 'running', attention: 'approval' },
  };
  const invalidCases = [
    { ...validDelta, extra: true },
    { ...validDelta, seq: '18446744073709551616' },
    { ...validDelta, seq: '01' },
    { ...validDelta, subscriptionId: '' },
    {
      ...validDelta,
      data: {
        sessionId: 'sess-1',
        changes: [{ kind: 'item_text_appended', itemId: 'item-1', text: 'x', truncated: 'no' }],
      },
    },
    {
      ...validDelta,
      data: {
        sessionId: 'sess-1',
        changes: [
          { kind: 'item_text_appended', itemId: 'item-1', text: 'x', truncated: false, extra: 1 },
        ],
      },
    },
    { ...validActivity, data: { sessionId: 'sess-1', status: 'running', extra: 1 } },
    { ...validActivity, data: { sessionId: 'sess-1', turnId: 't1' } },
    { ...validActivity, data: { sessionId: 'sess-1', status: 'completed', attention: 'approval' } },
    { ...validActivity, data: { sessionId: '' } },
  ];
  for (const ok of [validDelta, validActivity]) {
    const raw = JSON.stringify(ok);
    assert.deepEqual(decodeControlText(raw), decodeControlMessage(Buffer.from(raw, 'utf8')));
  }
  for (const bad of invalidCases) {
    const raw = JSON.stringify(bad);
    assert.throws(() => decodeControlMessage(Buffer.from(raw, 'utf8')), {
      message: 'invalid_request',
    });
    assert.throws(() => decodeControlText(raw), { message: 'invalid_request' });
  }
  assert.throws(() => decodeControlText('{"a":"\uD800"}'), { message: 'invalid_request' });
  const overLimit = JSON.stringify({
    ...validDelta,
    data: {
      sessionId: 'sess-1',
      changes: [
        {
          kind: 'item_text_appended',
          itemId: 'item-1',
          text: '终'.repeat(Math.ceil(MAX_CONTROL_MESSAGE_BYTES / 3) + 1),
          truncated: false,
        },
      ],
    },
  });
  assert.throws(() => decodeControlText(overLimit), { message: 'resource_exhausted' });
});
