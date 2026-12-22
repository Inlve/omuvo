import { once } from 'node:events';
import { writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { join } from 'node:path';
import { randomUUID } from 'node:crypto';

export async function installClaudePidWrapper(executable: string) {
  await writeFile(
    executable,
    [
      '#!/bin/sh',
      'for arg do',
      '  case "$arg" in',
      '    --print|-p)',
      '      printf \'%s\\n\' "$$" >> "$OMUVO_TEST_CLAUDE_PIDS" || exit 1',
      '      break ;;',
      '  esac',
      'done',
      'exec "$OMUVO_TEST_CLAUDE_REAL" "$@"',
      '',
    ].join('\n'),
    { mode: 0o700 },
  );
}

export async function installClaudeFixture(home: string, cleanup: Array<() => Promise<unknown>>) {
  let requests = 0;
  const server = createServer((request, response) => {
    request.resume();
    if (request.method !== 'POST' || !request.url?.startsWith('/v1/messages')) {
      response.writeHead(404).end();
      return;
    }
    requests++;
    response.writeHead(200, { 'Content-Type': 'text/event-stream', 'cache-control': 'no-store' });
    function send(type: string, fields: object) {
      response.write('event: ' + type + '\ndata: ' + JSON.stringify({ type, ...fields }) + '\n\n');
    }
    send('message_start', {
      message: {
        id: 'msg_' + randomUUID(),
        type: 'message',
        role: 'assistant',
        model: 'claude-sonnet-4-5',
        content: [],
        stop_reason: null,
        stop_sequence: null,
        usage: { input_tokens: 10, output_tokens: 0 },
      },
    });
    send('content_block_start', { index: 0, content_block: { type: 'text', text: '' } });
    for (const text of ['Local ', 'fixture answer']) {
      send('content_block_delta', { index: 0, delta: { type: 'text_delta', text } });
    }
    send('content_block_stop', { index: 0 });
    send('message_delta', {
      delta: { stop_reason: 'end_turn', stop_sequence: null },
      usage: { output_tokens: 3 },
    });
    send('message_stop', {});
    response.end();
  });
  server.listen(0, '127.0.0.1');
  cleanup.push(
    () =>
      new Promise<void>((resolve) => {
        server.closeAllConnections();
        server.close(() => resolve());
      }),
  );
  await once(server, 'listening');
  const address = server.address();
  if (!address || typeof address === 'string') throw new Error('Missing Claude fixture address');
  await writeFile(
    join(home, 'settings.json'),
    JSON.stringify({
      model: 'claude-sonnet-4-5',
      env: {
        ANTHROPIC_BASE_URL: 'http://127.0.0.1:' + address.port,
        ANTHROPIC_AUTH_TOKEN: 'fixture',
      },
    }),
  );
  return () => requests;
}
