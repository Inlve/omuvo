import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { Buffer } from 'node:buffer';
import { decodeControlMessage, MAX_HISTORY_PAGE_BYTES, MAX_HISTORY_PAGE_ITEMS } from './v1.ts';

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
