import {
  type InteractionResponse,
  isObject,
  isRuntimeStatus,
  isSessionList,
  isSessionSnapshot,
  isSessionSummary,
} from '@omuvo/protocol';

function sessionPath(id: string) {
  return `/sessions/${encodeURIComponent(id)}`;
}

export function errorMessage(error: unknown) {
  return error instanceof Error ? error.message : '操作失败';
}

export class RequestError extends Error {
  constructor(
    message: string,
    readonly code?: string,
  ) {
    super(message);
    this.name = 'RequestError';
  }
}

async function request(
  path: string,
  { body, signal }: { body?: object; signal?: AbortSignal } = {},
) {
  const reply = await fetch(`/api${path}`, {
    signal,
    ...(body === undefined
      ? {}
      : {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(body),
        }),
  });
  if (!reply.ok) {
    const details: unknown = await reply.json().catch(() => null);
    throw new RequestError(
      isObject(details) && typeof details.error === 'string' && details.error
        ? details.error
        : `请求失败（${reply.status}）`,
      isObject(details) && typeof details.code === 'string' ? details.code : undefined,
    );
  }
  const payload: unknown = await reply.json();
  return payload;
}

function validate<Value>(payload: unknown, accepts: (value: unknown) => value is Value): Value {
  if (!accepts(payload)) throw new Error('运行层响应格式不正确');
  return payload;
}

export const sessionsApi = {
  async status(signal?: AbortSignal) {
    return validate(await request('/status', { signal }), isRuntimeStatus);
  },
  async list(cursor?: string | null, signal?: AbortSignal) {
    const params = new URLSearchParams({ archived: 'false' });
    if (cursor) params.set('cursor', cursor);
    return validate(await request(`/sessions?${params}`, { signal }), isSessionList);
  },
  async create() {
    return validate(await request('/sessions', { body: {} }), isSessionSummary);
  },
  async read(id: string, signal?: AbortSignal) {
    return validate(await request(sessionPath(id), { signal }), isSessionSnapshot);
  },
  subscribe(id: string) {
    return new EventSource(`/api${sessionPath(id)}/events`);
  },
  parseSnapshot(data: string) {
    return validate(JSON.parse(data), isSessionSnapshot);
  },
  async send(id: string, text: string) {
    await request(`${sessionPath(id)}/send`, { body: { text } });
  },
  async stop(id: string) {
    await request(`${sessionPath(id)}/stop`, { body: {} });
  },
  async respond(id: string, body: InteractionResponse) {
    await request(`${sessionPath(id)}/respond`, { body });
  },
};
