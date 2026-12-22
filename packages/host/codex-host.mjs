import { randomUUID } from 'node:crypto';
import { realpath, stat } from 'node:fs/promises';
import { isAbsolute } from 'node:path';
import { openCodexProcess } from './codex-transport.mjs';
import { displayItem, displayThread, limitText } from './codex-items.mjs';

const ACTIVE = 'inProgress';
const MAX_ITEMS = 300;
const UUID = /^[a-f\d]{8}-(?:[a-f\d]{4}-){3}[a-f\d]{12}$/i;
const DELTAS = new Map([
  ['item/agentMessage/delta', 'assistant'],
  ['item/reasoning/summaryTextDelta', 'reasoning'],
  ['item/plan/delta', 'plan'],
  ['item/commandExecution/outputDelta', 'tool'],
  ['item/fileChange/outputDelta', 'tool'],
]);
const APPROVAL_METHODS = new Set([
  'item/commandExecution/requestApproval', 'item/fileChange/requestApproval',
]);
const DECISIONS = new Set(['accept', 'decline', 'cancel']);

export class HostError extends Error {
  constructor(status, code, message) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

function conflict() {
  return new HostError(409, 'session_busy', '会话正在处理消息或被其他客户端占用，请稍后重试。');
}

function makeState(thread) {
  return {
    session: displayThread(thread),
    items: (thread.turns ?? []).flatMap(turn => (turn.items ?? []).map(displayItem)).slice(-MAX_ITEMS),
    running: false, turnId: null, error: null, requests: new Map(), revision: 0, locked: false, loaded: false,
  };
}

function filteredHistory(states, threadId) {
  if (typeof threadId !== 'string' || !UUID.test(threadId)) {
    throw new HostError(400, 'invalid_session', '会话标识不正确。');
  }
  return states.get(threadId);
}

function putItem(state, item, replace = true) {
  const index = state.items.findIndex(current => current.id === item.id);
  if (index === -1) {
    state.items = [...state.items.slice(1 - MAX_ITEMS), item];
  } else if (replace) {
    state.items = state.items.with(index, item);
  }
}

function expose(state) {
  const { session, items, running, turnId, error, requests, revision } = state;
  return { session, items, running, turnId, error, requests: [...requests.values()].map(entry => entry.public), revision };
}

async function checkedWorkspace(cwd) {
  try {
    if (typeof cwd !== 'string' || !isAbsolute(cwd) || !(await stat(cwd)).isDirectory()) {
      throw new Error('Invalid directory');
    }
    return await realpath(cwd);
  } catch {
    throw new HostError(409, 'workspace_missing', '原会话的工作目录不可用。请恢复该目录后重试。');
  }
}

export function createCodexHost({ cwd, env, executable, publish = () => {} }) {
  let process;
  let closed = false;
  const states = new Map();
  const hydration = new Map();

  function changed(state) {
    state.revision++;
    publish(state.session.id, expose(state));
  }

  async function ready() {
    if (closed) throw new HostError(503, 'runtime_closed', '运行服务已关闭。');
    process ??= openCodexProcess({
      cwd, env, executable, onEvent,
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
      throw new HostError(503, 'codex_unavailable', error.message);
    }
    return active;
  }

  async function rpc(method, params) {
    const active = await ready();
    try {
      return await active.request(method, params);
    } catch (error) {
      if (/locked|already in use|already (active|running)|write lock|another process|another client/i.test(error.message)) throw conflict();
      if (method === 'thread/read' && /not found|no rollout|unknown thread/i.test(error.message)) {
        throw new HostError(404, 'session_missing', '找不到这条 Codex 会话。');
      }
      throw new HostError(502, 'codex_error', limitText(error.message).slice(0, 600));
    }
  }

  async function getState(id) {
    const existing = filteredHistory(states, id);
    if (existing) return existing;
    if (!hydration.has(id)) {
      hydration.set(id, rpc('thread/read', { threadId: id, includeTurns: true })
        .then(({ thread }) => {
          const state = states.get(id) ?? makeState(thread);
          states.set(id, state);
          return state;
        }).finally(() => hydration.delete(id)));
    }
    return hydration.get(id);
  }

  async function refresh(state) {
    if (state.createdHere && state.items.length === 0) return;
    try {
      const { thread } = await rpc('thread/read', { threadId: state.session.id, includeTurns: false });
      state.session = displayThread(thread);
      changed(state);
    } catch {
      // Completed live results are still available if history is not flushed yet.
    }
  }

  async function release(state) {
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

  async function finishTurn(state, turn) {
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

  function onRequest(message, state) {
    const { id, method, params } = message;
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
    const questions = input ? params.questions?.map(question => ({
      id: question.id,
      header: limitText(question.header),
      question: limitText(question.question),
      isOther: Boolean(question.isOther), isSecret: Boolean(question.isSecret),
      options: question.options?.map(option => ({
        label: limitText(option.label), description: limitText(option.description),
      })) ?? null,
    })) : undefined;
    state.requests.set(requestId, {
      id,
      public: {
        id: requestId, kind: approval ? 'approval' : 'input',
        title: approval ? limitText(params.command) || '审批文件变更' : 'Codex 需要你的回答',
        reason: limitText(params.reason), questions,
      },
    });
    changed(state);
  }

  function onEvent(message) {
    const { method, params = {} } = message;
    const state = states.get(params.threadId);
    if (typeof message.id === 'number' || typeof message.id === 'string') {
      onRequest(message, state);
      return;
    }
    if (!state) return;
    if (method === 'turn/started') {
      state.running = true;
      state.turnId = params.turn.id;
    } else if (method === 'turn/completed') {
      if (state.turnId && state.turnId !== params.turn?.id) return;
      void finishTurn(state, params.turn);
      return;
    } else if (method === 'item/started' || method === 'item/completed') {
      putItem(state, displayItem(params.item), method === 'item/completed');
    } else if (DELTAS.has(method)) {
      const prior = state.items.find(item => item.id === params.itemId);
      putItem(state, {
        ...(prior ?? { id: params.itemId, kind: DELTAS.get(method) }),
        text: limitText((prior?.text ?? '') + (params.delta ?? '')),
      });
    } else if (method === 'turn/plan/updated') {
      putItem(state, {
        id: 'plan:' + params.turnId, kind: 'plan',
        text: limitText([params.explanation, ...(params.plan ?? []).map(step =>
          '- [' + (step.status === 'completed' ? 'x' : ' ') + '] ' + step.step)].filter(Boolean).join('\n')),
      });
    } else if (method === 'turn/diff/updated') {
      putItem(state, { id: 'diff:' + params.turnId, kind: 'tool', title: '文件差异', text: limitText(params.diff) });
    } else if (method === 'serverRequest/resolved') {
      for (const [key, entry] of state.requests) if (entry.id === params.requestId) state.requests.delete(key);
    } else if (method === 'error') {
      state.error = limitText(params.error?.message) || 'Codex 遇到错误。';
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
        return { available: false, error: error.message };
      }
    },
    async list({ archived, cursor }) {
      const result = await rpc('thread/list', { archived, cursor, limit: 30, sortKey: 'updated_at' });
      const sessions = result.data.map(displayThread);
      if (!archived && !cursor) {
        const listed = new Set(sessions.map(session => session.id));
        for (const state of states.values()) {
          if (state.createdHere && state.loaded && !listed.has(state.session.id)) sessions.unshift(state.session);
        }
      }
      return { sessions, nextCursor: result.nextCursor ?? null };
    },
    async create() {
      const { thread } = await rpc('thread/start', { cwd, sandbox: 'read-only', approvalPolicy: 'on-request' });
      const state = makeState(thread);
      state.loaded = true;
      state.createdHere = true;
      states.set(thread.id, state);
      return state.session;
    },
    async detail(id) {
      return expose(await getState(id));
    },
    async send(id, input) {
      const state = await getState(id);
      if (state.running || state.locked) throw conflict();
      state.locked = true;
      state.running = true;
      state.error = null;
      changed(state);
      try {
        const originalWorkspace = await checkedWorkspace(state.session.cwd);
        if (!state.loaded) {
          const { thread } = await rpc('thread/resume', {
            threadId: id, cwd: state.session.cwd, excludeTurns: true, sandbox: 'read-only', approvalPolicy: 'on-request',
          });
          state.loaded = true;
          if (await checkedWorkspace(thread.cwd) !== originalWorkspace) {
            throw new HostError(409, 'workspace_changed', '续接时工作目录发生变化，已取消发送。');
          }
        }
        const { turn } = await rpc('turn/start', { threadId: id, input: [{ type: 'text', text: input, text_elements: [] }] });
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
        state.error = error.message;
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
    async stop(id) {
      const state = await getState(id);
      if (!state.running) return { ok: true };
      if (!state.turnId) throw conflict();
      await rpc('turn/interrupt', { threadId: id, turnId: state.turnId });
      return { ok: true };
    },
    async respond(id, { requestId, decision, answers }) {
      const state = await getState(id);
      const entry = state.requests.get(requestId);
      if (!entry || !process) throw new HostError(409, 'request_closed', '此项交互已结束。');
      let result;
      if (entry.public.kind === 'approval') {
        if (!DECISIONS.has(decision)) throw new HostError(400, 'invalid_answer', '请选择本次审批的处理方式。');
        result = { decision };
      } else {
        result = { answers: Object.fromEntries((entry.public.questions ?? []).map(question => {
          const values = answers?.[question.id];
          if (!Array.isArray(values) || values.length === 0 ||
              !values.every(value => typeof value === 'string' && value.length <= 10_000)) {
            throw new HostError(400, 'invalid_answer', '请回答当前提问。');
          }
          return [question.id, { answers: values }];
        })) };
      }
      process.reply(entry.id, result);
      state.requests.delete(requestId);
      changed(state);
      return { ok: true };
    },
    async close() {
      closed = true;
      await process?.close();
    },
  };
}
