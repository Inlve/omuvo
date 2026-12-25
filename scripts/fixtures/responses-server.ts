import type { ServerResponse } from 'node:http';

export interface ResponsesSseOptions {
  itemId: string;
  responseId: string;
  initialText: string;
}

export interface ResponsesSseStream {
  append(delta: string): void;
  complete(): void;
}

export function codexFixtureConfig(port: number): string {
  return [
    'model = "fixture"',
    'model_provider = "fixture"',
    'web_search = "disabled"',
    'check_for_update_on_startup = false',
    '[analytics]',
    'enabled = false',
    '[model_providers.fixture]',
    'name = "Loopback fixture"',
    'base_url = "http://127.0.0.1:' + port + '/v1"',
    'wire_api = "responses"',
    'requires_openai_auth = false',
    'stream_max_retries = 0',
    'request_max_retries = 0',
  ].join('\n');
}

export function streamResponsesSse(
  response: ServerResponse,
  options: ResponsesSseOptions,
): ResponsesSseStream {
  let text = options.initialText;
  const item = {
    id: options.itemId,
    type: 'message',
    role: 'assistant',
    status: 'completed',
    content: [{ type: 'output_text', text: options.initialText, annotations: [] }],
  };
  const result = {
    id: options.responseId,
    object: 'response',
    created_at: 1,
    status: 'completed',
    model: 'fixture',
    output: [item],
    usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 },
  };
  const send = (payload: object) => response.write('data: ' + JSON.stringify(payload) + '\n\n');
  response.writeHead(200, { 'Content-Type': 'text/event-stream' });
  send({ type: 'response.created', response: { ...result, status: 'in_progress', output: [] } });
  send({
    type: 'response.output_item.added',
    output_index: 0,
    item: { ...item, content: [], status: 'in_progress' },
  });
  send({
    type: 'response.output_text.delta',
    item_id: item.id,
    output_index: 0,
    content_index: 0,
    delta: options.initialText,
  });
  return {
    append(delta: string) {
      text += delta;
      send({
        type: 'response.output_text.delta',
        item_id: item.id,
        output_index: 0,
        content_index: 0,
        delta,
      });
    },
    complete() {
      const updated = { ...item, content: [{ ...item.content[0], text }] };
      send({ type: 'response.output_item.done', output_index: 0, item: updated });
      send({ type: 'response.completed', response: { ...result, output: [updated] } });
      response.end('data: [DONE]\n\n');
    },
  };
}
