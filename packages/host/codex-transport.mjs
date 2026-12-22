import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';

const MAX_REQUEST_MS = 15_000;

export function openCodexProcess({ executable = 'codex', cwd, env = process.env, onEvent, onClose }) {
  const child = spawn(executable, ['app-server', '--listen', 'stdio://'], {
    cwd, env, stdio: ['pipe', 'pipe', 'ignore'],
  });
  const pending = new Map();
  const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
  let nextId = 1;
  let disconnected;
  let timedOut = false;

  function disconnect(error) {
    if (disconnected) return;
    disconnected = error;
    for (const request of pending.values()) request.reject(error);
    pending.clear();
    onClose?.(error);
  }

  child.on('error', error => {
    disconnect(new Error(error.code === 'ENOENT' ? 'Codex is not installed or is unavailable on PATH.' : 'Could not launch Codex.', {
      cause: error,
    }));
  });
  child.stdin.on('error', () => disconnect(new Error('Codex input is unavailable.')));
  const exited = new Promise(resolve => child.once('close', () => {
    lines.close();
    disconnect(new Error('The Codex process has stopped.'));
    resolve();
  }));

  function send(message) {
    if (disconnected) throw disconnected;
    child.stdin.write(JSON.stringify(message) + '\n');
  }

  lines.on('line', line => {
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      disconnect(new Error('Codex sent an invalid protocol frame.'));
      child.kill();
      return;
    }
    if (!message || typeof message !== 'object') return;
    if (typeof message.method === 'string') {
      onEvent?.(message);
      return;
    }
    const request = pending.get(message.id);
    if (!request) return;
    pending.delete(message.id);
    if (message.error) {
      const error = new Error(message.error.message || 'Codex rejected the request.');
      error.rpcCode = message.error.code;
      request.reject(error);
    } else {
      request.resolve(message.result);
    }
  });

  async function request(method, params) {
    if (timedOut) throw new Error('Codex stopped responding. Restart the runtime before continuing.');
    const id = nextId++;
    let timer;
    try {
      return await new Promise((resolve, reject) => {
        pending.set(id, { resolve, reject });
        timer = setTimeout(() => {
          timedOut = true;
          reject(new Error('Codex did not acknowledge the request. Restart the runtime before continuing.'));
        }, MAX_REQUEST_MS);
        send({ id, method, params });
      });
    } finally {
      clearTimeout(timer);
      pending.delete(id);
    }
  }

  async function close() {
    child.stdin.end();
    const timer = setTimeout(() => child.kill('SIGKILL'), 2000);
    try {
      await exited;
    } finally {
      clearTimeout(timer);
    }
  }

  const ready = request('initialize', {
    clientInfo: { name: 'omuvo', title: 'omuvo', version: '0.1.0' },
    capabilities: { experimentalApi: true, requestAttestation: false },
  }).then(() => send({ method: 'initialized' }));
  return {
    ready, request, close,
    reply: (id, result) => send({ id, result }),
    reject: (id, message) => send({ id, error: { code: -32601, message } }),
  };
}
