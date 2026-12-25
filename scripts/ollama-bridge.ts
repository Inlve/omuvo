import { randomUUID } from 'node:crypto';
import { createInterface } from 'node:readline';

export const model =
  process.env.OMUVO_OLLAMA_MODEL?.trim() || 'guoxuter/ov_intent_analysis_sft:v7_q8';
const api = 'http://127.0.0.1:11434/api/';
const requestTimeoutMs = 60_000;
const maxPromptBytes = 8192;
const maxAnswerBytes = 4096;
const maxFrameBytes = 131_072;
const maxThreads = 16;
const maxContextMessages = 6;

async function ollama(method: 'show' | 'chat', body: object, signal: AbortSignal) {
  const response = await fetch(api + method, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ model, ...body }),
    redirect: 'error',
    signal,
  });
  if (!response.ok || !response.body) {
    await response.body?.cancel();
    throw new Error('Local Ollama refused the request');
  }
  return response.body;
}

export async function verifyLocalModel() {
  const body = await ollama('show', {}, AbortSignal.timeout(5_000));
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let result = '';
  let size = 0;
  try {
    for (;;) {
      const chunk = await reader.read();
      if (chunk.done) break;
      size += chunk.value.length;
      if (size > 1_048_576) throw new Error('Model metadata exceeded its limit');
      result += decoder.decode(chunk.value, { stream: true });
    }
  } finally {
    await reader.cancel();
  }
  const data = JSON.parse(result + decoder.decode()) as {
    remote_host?: string;
    remote_model?: string;
    details?: { format?: string };
  };
  if (data.remote_host || data.remote_model || data.details?.format !== 'gguf') {
    throw new Error('A local GGUF model is required');
  }
}

type Input = { type: 'text'; text: string };
type Item =
  | { id: string; type: 'userMessage'; content: Input[] }
  | { id: string; type: 'agentMessage'; text: string };
type Turn = {
  id: string;
  status: 'inProgress' | 'completed' | 'interrupted' | 'failed';
  items: Item[];
};
type Thread = {
  id: string;
  cwd: string;
  preview: string;
  createdAt: number;
  updatedAt: number;
  turns: Turn[];
  loaded: boolean;
};
type Request = {
  id?: number | string;
  method?: string;
  params?: {
    archived?: boolean;
    cursor?: string;
    limit?: number;
    includeTurns?: boolean;
    cwd?: string;
    threadId?: string;
    turnId?: string;
    input?: Input[];
  };
};

function limitText(text: string, budget: number) {
  const bytes = Buffer.from(text);
  if (bytes.length <= budget) return text;
  return new TextDecoder().decode(bytes.subarray(0, Math.max(0, budget))).replace(/\uFFFD$/u, '');
}

function emit(value: object) {
  process.stdout.write(JSON.stringify(value) + '\n');
}

function notify(method: string, params: object) {
  emit({ method, params });
}

async function streamReply(
  messages: Array<{ role: 'user' | 'assistant'; content: string }>,
  signal: AbortSignal,
  onText: (text: string) => boolean,
) {
  const body = await ollama(
    'chat',
    { messages, stream: true, think: false, keep_alive: '30s', options: { num_predict: 256 } },
    signal,
  );
  const reader = body.getReader();
  const decoder = new TextDecoder();
  let pending = '';
  function applyFrame(line: string) {
    if (!line.trim()) return false;
    const frame = JSON.parse(line) as {
      done?: boolean;
      message?: { content?: string };
      error?: unknown;
    };
    if (frame.error) throw new Error('Local model error');
    const text = frame.message?.content;
    return (typeof text === 'string' && onText(text)) || frame.done === true;
  }
  try {
    for (;;) {
      const chunk = await reader.read();
      if (chunk.done) {
        if (applyFrame(pending + decoder.decode())) return;
        throw new Error('Local model stream ended without completion');
      }
      pending += decoder.decode(chunk.value, { stream: true });
      let boundary = pending.indexOf('\n');
      while (boundary !== -1) {
        if (boundary > maxFrameBytes) throw new Error('Local model frame exceeded its limit');
        if (applyFrame(pending.slice(0, boundary))) return;
        pending = pending.slice(boundary + 1);
        boundary = pending.indexOf('\n');
      }
      if (pending.length > maxFrameBytes) throw new Error('Local model frame exceeded its limit');
    }
  } finally {
    await reader.cancel();
  }
}

function fromContext(thread: Thread) {
  return thread.turns
    .filter((turn, index) => turn.status === 'completed' || index === thread.turns.length - 1)
    .flatMap((turn) =>
      turn.items.flatMap((item) => {
        const content =
          item.type === 'userMessage'
            ? item.content.map((part) => part.text).join('\n')
            : item.text;
        const role = item.type === 'userMessage' ? ('user' as const) : ('assistant' as const);
        return content ? [{ role, content }] : [];
      }),
    )
    .slice(-(maxContextMessages - 1));
}

function publicThread(thread: Thread, includeTurns = false) {
  return {
    id: thread.id,
    cwd: thread.cwd,
    preview: thread.preview,
    createdAt: thread.createdAt,
    updatedAt: thread.updatedAt,
    turns: includeTurns ? thread.turns : [],
  };
}

function run() {
  const cwd = process.env.OMUVO_OLLAMA_WORKSPACE;
  if (!cwd) throw new Error('Ollama development workspace is required');
  const threads = new Map<string, Thread>();
  const active = new Map<string, AbortController>();
  const input = createInterface({ input: process.stdin, crlfDelay: Infinity });

  async function complete(
    thread: Thread,
    turn: Turn,
    answer: Extract<Item, { type: 'agentMessage' }>,
  ) {
    const controller = new AbortController();
    active.set(thread.id, controller);
    const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(requestTimeoutMs)]);
    const scope = { threadId: thread.id, turnId: turn.id };
    try {
      await streamReply(fromContext(thread), signal, (delta) => {
        const remaining = maxAnswerBytes - Buffer.byteLength(answer.text);
        const text = limitText(delta, remaining);
        if (text && !signal.aborted) {
          answer.text += text;
          notify('item/agentMessage/delta', { ...scope, itemId: answer.id, delta: text });
        }
        return text.length < delta.length || Buffer.byteLength(answer.text) >= maxAnswerBytes;
      });
      turn.status = answer.text ? 'completed' : 'failed';
    } catch {
      turn.status = controller.signal.aborted ? 'interrupted' : 'failed';
    } finally {
      active.delete(thread.id);
      notify('item/completed', {
        ...scope,
        item: {
          ...answer,
          status: turn.status === 'interrupted' ? 'interrupted' : turn.status,
        },
      });
      notify('turn/completed', { threadId: thread.id, turn: { id: turn.id, status: turn.status } });
    }
  }

  input.on('line', (line) => {
    if (line.length > maxFrameBytes) return input.close();
    let parsed: unknown;
    try {
      parsed = JSON.parse(line);
    } catch {
      return;
    }
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return;
    const request = parsed as Request;
    if (request.id === undefined) return;
    const reply = (result: object) => emit({ id: request.id, result });
    const reject = (code: number, message: string) =>
      emit({ id: request.id, error: { code, message } });
    const params = request.params;
    const thread = threads.get(params?.threadId ?? '');
    switch (request.method) {
      case 'initialize':
        return reply({});
      case 'thread/start': {
        if (params?.cwd !== cwd || threads.size >= maxThreads)
          return reject(-32602, 'Development workspace or thread limit');
        const stamp = Math.floor(Date.now() / 1000);
        const created: Thread = {
          id: randomUUID(),
          cwd,
          preview: 'Ollama',
          createdAt: stamp,
          updatedAt: stamp,
          turns: [],
          loaded: true,
        };
        threads.set(created.id, created);
        return reply({ thread: publicThread(created) });
      }
      case 'thread/list':
      case 'thread/loaded/list': {
        const loaded = request.method === 'thread/loaded/list';
        const items = [...threads.values()]
          .reverse()
          .filter((entry) => !params?.archived && (loaded ? entry.loaded : entry.turns.length > 0));
        const offset = Number(params?.cursor ?? 0);
        if (!Number.isSafeInteger(offset) || offset < 0) return reject(-32602, 'Invalid cursor');
        const limit = Math.min(Math.max(params?.limit ?? maxThreads, 1), maxThreads);
        const end = offset + limit;
        return reply({
          data: items.slice(offset, end).map((entry) => (loaded ? entry.id : publicThread(entry))),
          nextCursor: end < items.length ? String(end) : null,
        });
      }
      case 'thread/read':
      case 'thread/resume':
        if (!thread) return reject(-32602, 'Development thread not found');
        if (request.method === 'thread/resume') {
          if (params?.cwd !== cwd) return reject(-32602, 'Development workspace mismatch');
          thread.loaded = true;
        }
        return reply({ thread: publicThread(thread, params?.includeTurns) });
      case 'thread/unsubscribe':
        if (!thread || active.has(thread.id))
          return reject(-32602, 'Cannot unload development thread');
        thread.loaded = false;
        reply({ status: 'unsubscribed' });
        return notify('thread/closed', { threadId: thread.id });
      case 'turn/start': {
        const text = params?.input?.[0]?.text;
        if (
          !thread?.loaded ||
          active.size > 0 ||
          params?.input?.length !== 1 ||
          params.input[0].type !== 'text' ||
          !text ||
          Buffer.byteLength(text) > maxPromptBytes
        )
          return reject(-32602, 'Invalid or busy development turn');
        const user: Item = {
          id: randomUUID(),
          type: 'userMessage',
          content: [{ type: 'text', text }],
        };
        const answer: Item = { id: randomUUID(), type: 'agentMessage', text: '' };
        const turn: Turn = { id: randomUUID(), status: 'inProgress', items: [user, answer] };
        if (thread.turns.length === 8) thread.turns.shift();
        if (thread.preview === 'Ollama') thread.preview = limitText(text.split('\n')[0], 180);
        thread.turns.push(turn);
        thread.updatedAt = Math.floor(Date.now() / 1000);
        const scope = { threadId: thread.id, turnId: turn.id };
        const nativeTurn = { id: turn.id, status: turn.status };
        notify('turn/started', { threadId: thread.id, turn: nativeTurn });
        notify('item/completed', { ...scope, item: user });
        notify('item/started', { ...scope, item: answer });
        reply({ turn: nativeTurn });
        void complete(thread, turn, answer);
        return;
      }
      case 'turn/interrupt': {
        const controller = thread && active.get(thread.id);
        if (!controller || thread.turns.at(-1)?.id !== params?.turnId)
          return reject(-32602, 'Development turn not found');
        controller.abort();
        return reply({});
      }
      default:
        return reject(-32601, 'Unsupported development method');
    }
  });
  input.once('close', () => {
    for (const controller of active.values()) controller.abort();
  });
}

if (import.meta.main) run();
