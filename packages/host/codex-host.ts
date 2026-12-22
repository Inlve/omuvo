import type { Interaction, SessionSnapshot } from '@omuvo/protocol';
import { randomUUID } from 'node:crypto';
import { realpath, stat } from 'node:fs/promises';
import { isAbsolute } from 'node:path';
import { openCodexProcess } from './codex-transport.ts';
import type { Notification, RequestId } from './codex-transport.ts';
import {
  displayItem,
  displayThread,
  isRecord,
  limitText,
  nativeItem,
  nativeThread,
  nativeTurn,
} from './codex-items.ts';
import type { NativeThread, NativeTurn, TimelineItem } from './codex-items.ts';

const MAX_ITEMS = 300;
const UUID = /^[a-f\d]{8}-(?:[a-f\d]{4}-){3}[a-f\d]{12}$/i;
const DELTAS = new Map<string, TimelineItem['kind']>([
  ['item/agentMessage/delta', 'assistant'],
  ['item/reasoning/summaryTextDelta', 'reasoning'],
  ['item/plan/delta', 'plan'],
  ['item/commandExecution/outputDelta', 'tool'],
  ['item/fileChange/outputDelta', 'tool'],
]);
const APPROVAL_METHODS = new Set([
  'item/commandExecution/requestApproval',
  'item/fileChange/requestApproval',
]);
const DECISIONS = new Set(['accept', 'decline', 'cancel']);

export class HostError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

type Session = ReturnType<typeof displayThread>;

interface State {
  session: Session;
  items: TimelineItem[];
  running: boolean;
  turnId: string | null;
  error: string | null;
  requests: Map<string, { id: RequestId; public: Interaction }>;
  revision: number;
  locked: boolean;
  loaded: boolean;
  createdHere?: boolean;
}

interface HostOptions {
  cwd: string;
  env?: NodeJS.ProcessEnv;
  executable?: string;
  publish?: (id: string, snapshot: SessionSnapshot) => void;
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function requireNativeThread(value: unknown): NativeThread {
  const thread = isRecord(value) ? nativeThread(value.thread) : undefined;
  if (!thread) throw new HostError(502, 'codex_error', 'Codex 返回了无效的会话数据。');
  return thread;
}

function requireNativeTurn(value: unknown): NativeTurn {
  const turn = isRecord(value) ? nativeTurn(value.turn) : undefined;
  if (!turn) throw new HostError(502, 'codex_error', 'Codex 返回了无效的轮次数据。');
  return turn;
}

function conflict() {
  return new HostError(409, 'session_busy', '会话正在处理消息或被其他客户端占用，请稍后重试。');
}

function makeState(thread: NativeThread): State {
  return {
    session: displayThread(thread),
    items: (thread.turns ?? [])
      .flatMap((turn) => (turn.items ?? []).map(displayItem))
      .slice(-MAX_ITEMS),
    running: false,
    turnId: null,
    error: null,
    requests: new Map(),
    revision: 0,
    locked: false,
    loaded: false,
  };
}

function filteredHistory(states: Map<string, State>, threadId: string) {
  if (typeof threadId !== 'string' || !UUID.test(threadId)) {
    throw new HostError(400, 'invalid_session', '会话标识不正确。');
  }
  return states.get(threadId);
}

function putItem(state: State, item: TimelineItem, replace = true) {
  const index = state.items.findIndex((current) => current.id === item.id);
  if (index === -1) {
    state.items = [...state.items.slice(1 - MAX_ITEMS), item];
  } else if (replace) {
    state.items = state.items.with(index, item);
  }
}

function expose(state: State): SessionSnapshot {
  const { session, items, running, turnId, error, requests, revision } = state;
  return {
    session,
    items,
    running,
    turnId,
    error,
    requests: [...requests.values()].map((entry) => entry.public),
    revision,
  };
}

async function checkedWorkspace(cwd: string) {
  try {
    if (typeof cwd !== 'string' || !isAbsolute(cwd) || !(await stat(cwd)).isDirectory()) {
      throw new Error('Invalid directory');
    }
    return await realpath(cwd);
  } catch {
    throw new HostError(409, 'workspace_missing', '原会话的工作目录不可用。请恢复该目录后重试。');
  }
}

export function createCodexHost({ cwd, env, executable, publish }: HostOptions) {
  let process: ReturnType<typeof openCodexProcess> | undefined;
  let closed = false;
  const states = new Map<string, State>();
  const hydration = new Map<string, Promise<State>>();

  function changed(state: State) {
    state.revision++;
    publish?.(state.session.id, expose(state));
  }

  async function ready() {
    if (closed) throw new HostError(503, 'runtime_closed', '运行服务已关闭。');
    process ??= openCodexProcess({
      cwd,
      env,
      executable,
      onEvent,
      onClose(error) {
        process = undefined;
        for (const state of states.values()) {
          if (state.running || state.locked) state.error = error.message;
          state.loaded = false;
          state.running = false;
          state.turnId = null;
          state.requests.clear();
          changed(state);
        }
      },
    });
    const active = process;
    try {
      await active.ready;
    } catch (error) {
      await active.close();
      throw new HostError(503, 'codex_unavailable', messageOf(error));
    }
    return active;
  }

  async function rpc(method: string, params: object) {
    const active = await ready();
    try {
      return await active.request(method, params);
    } catch (error) {
      const message = messageOf(error);
      if (
        /locked|already in use|already (active|running)|write lock|another process|another client/i.test(
          message,
        )
      )
        throw conflict();
      if (method === 'thread/read' && /not found|no rollout|unknown thread/i.test(message)) {
        throw new HostError(404, 'session_missing', '找不到这条 Codex 会话。');
      }
      throw new HostError(502, 'codex_error', limitText(message).slice(0, 600));
    }
  }

  async function getState(id: string) {
    const existing = filteredHistory(states, id);
    if (existing) return existing;
    let pending = hydration.get(id);
    if (!pending) {
      pending = rpc('thread/read', { threadId: id, includeTurns: true })
        .then((result) => {
          const state = states.get(id) ?? makeState(requireNativeThread(result));
          states.set(id, state);
          return state;
        })
        .finally(() => hydration.delete(id));
      hydration.set(id, pending);
    }
    return pending;
  }

  async function refresh(state: State) {
    if (state.createdHere && state.items.length === 0) return;
    try {
      const thread = requireNativeThread(
        await rpc('thread/read', { threadId: state.session.id, includeTurns: false }),
      );
      state.session = displayThread(thread);
      changed(state);
    } catch {
      // Completed live results are still available if history is not flushed yet.
    }
  }

  async function release(state: State) {
    if (!state.loaded) return;
    const active = process;
    if (!active) return;
    try {
      await active.request('thread/unsubscribe', { threadId: state.session.id });
      state.loaded = false;
    } catch {
      state.error ||= '无法确认当前会话已释放。';
    }
  }

  async function finishTurn(state: State, turn: NativeTurn) {
    for (const item of turn.items ?? []) putItem(state, displayItem(item));
    state.turnId = null;
    state.running = false;
    state.requests.clear();
    state.error = limitText(turn.error?.message) || null;
    changed(state);
    if (state.locked) return;
    state.locked = true;
    try {
      await release(state);
      await refresh(state);
    } finally {
      state.locked = false;
      changed(state);
    }
  }

  function onRequest(
    id: RequestId,
    method: string,
    params: Record<string, unknown>,
    state: State | undefined,
  ) {
    if (!state?.running && !state?.locked) {
      process?.reject(id, 'There is no active turn for this request.');
      return;
    }
    const requestId = randomUUID();
    const approval = APPROVAL_METHODS.has(method);
    const input = method === 'item/tool/requestUserInput';
    if (!approval && !input) {
      process?.reject(id, 'This interaction is not supported by omuvo.');
      return;
    }
    const questions =
      input && Array.isArray(params.questions)
        ? params.questions
            .filter(isRecord)
            .filter(
              (question): question is Record<string, unknown> & { id: string } =>
                typeof question.id === 'string',
            )
            .map((question) => ({
              id: question.id,
              header: limitText(question.header),
              question: limitText(question.question),
              isOther: Boolean(question.isOther),
              isSecret: Boolean(question.isSecret),
              options: Array.isArray(question.options)
                ? question.options.filter(isRecord).map((option) => ({
                    label: limitText(option.label),
                    description: limitText(option.description),
                  }))
                : null,
            }))
        : undefined;
    state.requests.set(requestId, {
      id,
      public: {
        id: requestId,
        kind: approval ? 'approval' : 'input',
        title: approval ? limitText(params.command) || '审批文件变更' : 'Codex 需要你的回答',
        reason: limitText(params.reason),
        questions,
      },
    });
    changed(state);
  }

  function onEvent(message: Notification) {
    const { method } = message;
    const params = isRecord(message.params) ? message.params : {};
    const state = typeof params.threadId === 'string' ? states.get(params.threadId) : undefined;
    if (message.id !== undefined) {
      onRequest(message.id, method, params, state);
      return;
    }
    if (!state) return;
    const deltaKind = DELTAS.get(method);
    if (method === 'turn/started') {
      const turn = nativeTurn(params.turn);
      if (!turn) return;
      state.running = true;
      state.turnId = turn.id;
    } else if (method === 'turn/completed') {
      const turn = nativeTurn(params.turn);
      if (!turn || (state.turnId && state.turnId !== turn.id)) return;
      void finishTurn(state, turn);
      return;
    } else if (method === 'item/started' || method === 'item/completed') {
      const item = nativeItem(params.item);
      if (!item) return;
      putItem(state, displayItem(item), method === 'item/completed');
    } else if (deltaKind) {
      if (typeof params.itemId !== 'string') return;
      const prior = state.items.find((item) => item.id === params.itemId);
      putItem(state, {
        ...(prior ?? { id: params.itemId, kind: deltaKind }),
        text: limitText((prior?.text ?? '') + limitText(params.delta)),
      });
    } else if (method === 'turn/plan/updated') {
      if (typeof params.turnId !== 'string') return;
      const steps = Array.isArray(params.plan) ? params.plan.filter(isRecord) : [];
      putItem(state, {
        id: 'plan:' + params.turnId,
        kind: 'plan',
        text: limitText(
          [
            params.explanation,
            ...steps.map(
              (step) =>
                '- [' + (step.status === 'completed' ? 'x' : ' ') + '] ' + limitText(step.step),
            ),
          ]
            .filter(Boolean)
            .join('\n'),
        ),
      });
    } else if (method === 'turn/diff/updated') {
      if (typeof params.turnId !== 'string') return;
      putItem(state, {
        id: 'diff:' + params.turnId,
        kind: 'tool',
        title: '文件差异',
        text: limitText(params.diff),
      });
    } else if (method === 'serverRequest/resolved') {
      for (const [key, entry] of state.requests)
        if (entry.id === params.requestId) state.requests.delete(key);
    } else if (method === 'error') {
      state.error =
        (isRecord(params.error) ? limitText(params.error.message) : '') || 'Codex 遇到错误。';
    } else {
      return;
    }
    changed(state);
  }

  return {
    async status() {
      try {
        await ready();
        return { available: true };
      } catch (error) {
        return { available: false, error: messageOf(error) };
      }
    },
    async list({ archived, cursor }: { archived: boolean; cursor: string | null }) {
      const result = await rpc('thread/list', {
        archived,
        cursor,
        limit: 30,
        sortKey: 'updated_at',
      });
      if (!isRecord(result) || !Array.isArray(result.data)) {
        throw new HostError(502, 'codex_error', 'Codex 返回了无效的会话列表。');
      }
      const sessions = result.data
        .map(nativeThread)
        .filter((thread) => thread !== undefined)
        .map(displayThread);
      if (!archived && !cursor) {
        const listed = new Set(sessions.map((session) => session.id));
        for (const state of states.values()) {
          if (state.createdHere && state.loaded && !listed.has(state.session.id))
            sessions.unshift(state.session);
        }
      }
      return {
        sessions,
        nextCursor: typeof result.nextCursor === 'string' ? result.nextCursor : null,
      };
    },
    async create() {
      const thread = requireNativeThread(
        await rpc('thread/start', { cwd, sandbox: 'read-only', approvalPolicy: 'on-request' }),
      );
      const state = makeState(thread);
      state.loaded = true;
      state.createdHere = true;
      states.set(thread.id, state);
      return state.session;
    },
    async detail(id: string) {
      return expose(await getState(id));
    },
    async send(id: string, input: string) {
      const state = await getState(id);
      if (state.running || state.locked) throw conflict();
      state.locked = true;
      state.running = true;
      state.error = null;
      changed(state);
      try {
        const originalWorkspace = await checkedWorkspace(state.session.cwd);
        if (!state.loaded) {
          const thread = requireNativeThread(
            await rpc('thread/resume', {
              threadId: id,
              cwd: state.session.cwd,
              excludeTurns: true,
              sandbox: 'read-only',
              approvalPolicy: 'on-request',
            }),
          );
          state.loaded = true;
          if ((await checkedWorkspace(thread.cwd)) !== originalWorkspace) {
            throw new HostError(409, 'workspace_changed', '续接时工作目录发生变化，已取消发送。');
          }
        }
        const turn = requireNativeTurn(
          await rpc('turn/start', {
            threadId: id,
            input: [{ type: 'text', text: input, text_elements: [] }],
          }),
        );
        if (state.running) {
          state.turnId = turn.id;
          for (const item of turn.items ?? []) putItem(state, displayItem(item), false);
          changed(state);
        }
        return { turnId: turn.id };
      } catch (error) {
        state.running = false;
        state.turnId = null;
        state.requests.clear();
        state.error = messageOf(error);
        throw error;
      } finally {
        if (!state.running) {
          await release(state);
          await refresh(state);
        }
        state.locked = false;
        changed(state);
      }
    },
    async stop(id: string) {
      const state = await getState(id);
      if (!state.running) return { ok: true };
      if (!state.turnId) throw conflict();
      await rpc('turn/interrupt', { threadId: id, turnId: state.turnId });
      return { ok: true };
    },
    async respond(id: string, { requestId, decision, answers }: Record<string, unknown>) {
      const state = await getState(id);
      const entry = typeof requestId === 'string' ? state.requests.get(requestId) : undefined;
      if (!entry || !process) throw new HostError(409, 'request_closed', '此项交互已结束。');
      let result;
      if (entry.public.kind === 'approval') {
        if (typeof decision !== 'string' || !DECISIONS.has(decision))
          throw new HostError(400, 'invalid_answer', '请选择本次审批的处理方式。');
        result = { decision };
      } else {
        result = {
          answers: Object.fromEntries(
            (entry.public.questions ?? []).map((question) => {
              const values = isRecord(answers) ? answers[question.id] : undefined;
              if (
                !Array.isArray(values) ||
                values.length === 0 ||
                !values.every((value) => typeof value === 'string' && value.length <= 10_000)
              ) {
                throw new HostError(400, 'invalid_answer', '请回答当前提问。');
              }
              return [question.id, { answers: values }];
            }),
          ),
        };
      }
      process.reply(entry.id, result);
      state.requests.delete(entry.public.id);
      changed(state);
      return { ok: true };
    },
    async close() {
      closed = true;
      await process?.close();
    },
  };
}
