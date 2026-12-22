import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { Buffer } from 'node:buffer';
import { decodeControlMessage } from './v1.ts';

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
