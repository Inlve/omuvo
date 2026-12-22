import { once } from 'node:events';
import { mkdir, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { join } from 'node:path';

export async function installPiFixture(
  agentDirectory: string,
  cleanup: Array<() => Promise<unknown>>,
) {
  const requests: Array<{ body: string; complete: () => void }> = [];
  const server = createServer(async (request, response) => {
    if (request.method !== 'POST' || request.url !== '/v1/chat/completions') {
      request.resume();
      response.writeHead(404).end();
      return;
    }
    request.setEncoding('utf8');
    let body = '';
    for await (const chunk of request) body += chunk;
    const id = `pi-fixture-${requests.length + 1}`;
    response.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-store' });
    const send = (delta: object, finishReason: string | null) => {
      const chunk = {
        id,
        object: 'chat.completion.chunk',
        created: 1,
        model: 'fixture',
        choices: [{ index: 0, delta, finish_reason: finishReason }],
      };
      response.write(`data: ${JSON.stringify(chunk)}\n\n`);
    };
    requests.push({
      body,
      complete() {
        send({}, 'stop');
        response.end('data: [DONE]\n\n');
      },
    });
    send({ role: 'assistant', content: `Local Pi fixture reply ${requests.length}` }, null);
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
  if (!address || typeof address === 'string') throw new Error('Missing Pi fixture address');
  await mkdir(agentDirectory, { recursive: true });
  await Promise.all([
    writeFile(
      join(agentDirectory, 'models.json'),
      JSON.stringify({
        providers: {
          fixture: {
            api: 'openai-completions',
            baseUrl: `http://127.0.0.1:${address.port}/v1`,
            apiKey: 'fixture',
            models: [
              {
                id: 'fixture',
                name: 'Fixture',
                input: ['text'],
                contextWindow: 20_000,
                maxTokens: 1024,
              },
            ],
          },
        },
      }),
    ),
    writeFile(
      join(agentDirectory, 'settings.json'),
      JSON.stringify({
        defaultProvider: 'fixture',
        defaultModel: 'fixture',
      }),
    ),
  ]);
  return requests;
}
