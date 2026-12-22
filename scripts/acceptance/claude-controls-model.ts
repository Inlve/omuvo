import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { join } from 'node:path';

export type ReadCase = {
  prompt: string;
  path: string;
  tool?: string;
  reply: string;
};

type ModelBlock = {
  type: string;
  text?: string;
  tool_use_id?: string;
  content?: unknown;
  is_error?: boolean;
};

type ModelRequest = {
  messages: Array<{ role: string; content: string | ModelBlock[] }>;
  tools?: Array<{ name: string }>;
};

function blocks(content: string | ModelBlock[]): ModelBlock[] {
  return typeof content === 'string' ? [{ type: 'text', text: content }] : content;
}

export async function installClaudeControlsModel(
  home: string,
  cases: ReadCase[],
  cleanup: Array<() => Promise<unknown>>,
) {
  const requests: Array<{ prompt: string; tools: string[]; result?: ModelBlock }> = [];
  const server = createServer(async (request, response) => {
    if (request.method !== 'POST' || !/^\/v1\/messages(?:\?|$)/u.test(request.url ?? '')) {
      request.resume();
      response.writeHead(404).end();
      return;
    }
    request.setEncoding('utf8');
    let body = '';
    for await (const chunk of request) body += chunk;
    const payload = JSON.parse(body) as ModelRequest;
    const prompt = payload.messages
      .filter(({ role }) => role === 'user')
      .flatMap(({ content }) => blocks(content))
      .map(({ text }) => text)
      .findLast((text) => cases.some((entry) => entry.prompt === text));
    const index = cases.findIndex((entry) => entry.prompt === prompt);
    if (index < 0) {
      response.writeHead(400).end();
      return;
    }
    const entry = cases[index];
    const toolId = `toolu_fixture_${index}`;
    const result = payload.messages
      .filter(({ role }) => role === 'user')
      .flatMap(({ content }) => blocks(content))
      .find((block) => block.type === 'tool_result' && block.tool_use_id === toolId);
    requests.push({
      prompt: entry.prompt,
      tools: (payload.tools ?? []).map(({ name }) => name),
      result,
    });
    response.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-store' });
    const send = (type: string, fields: object) => {
      response.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...fields })}\n\n`);
    };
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
    send('content_block_start', {
      index: 0,
      content_block: result
        ? { type: 'text', text: '' }
        : { type: 'tool_use', id: toolId, name: entry.tool ?? 'Read', input: {} },
    });
    send('content_block_delta', {
      index: 0,
      delta: result
        ? { type: 'text_delta', text: entry.reply }
        : { type: 'input_json_delta', partial_json: JSON.stringify({ file_path: entry.path }) },
    });
    send('content_block_stop', { index: 0 });
    send('message_delta', {
      delta: { stop_reason: result ? 'end_turn' : 'tool_use', stop_sequence: null },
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
  const environment = {
    ANTHROPIC_BASE_URL: `http://127.0.0.1:${address.port}`,
    ANTHROPIC_API_KEY: 'fixture',
  };
  await writeFile(
    join(home, 'settings.json'),
    JSON.stringify({
      model: 'claude-sonnet-4-5',
      permissions: { allow: ['Read'] },
    }),
  );
  return { requests, environment };
}
