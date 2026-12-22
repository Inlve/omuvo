import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { isRecord } from './codex-items.ts';
import manifest from './package.json' with { type: 'json' };

const MAX_REQUEST_MS = 15_000;

export type RequestId = string | number;
export interface Notification {
  method: string;
  id?: RequestId;
  params?: unknown;
}

interface ProcessOptions {
  executable?: string;
  cwd: string;
  env?: NodeJS.ProcessEnv;
  onEvent?: (message: Notification) => void;
  onClose?: (error: Error) => void;
}

interface PendingRequest {
  resolve: (result: unknown) => void;
  reject: (error: Error) => void;
}

export function openCodexProcess({
  executable = 'codex',
  cwd,
  env = process.env,
  onEvent,
  onClose,
}: ProcessOptions) {
  const child = spawn(executable, ['app-server', '--listen', 'stdio://'], {
    cwd,
    env,
    stdio: ['pipe', 'pipe', 'ignore'],
  });
  const pending = new Map<number, PendingRequest>();
  const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
  let nextId = 1;
  let disconnected: Error | undefined;
  let timedOut = false;

  function disconnect(error: Error) {
    if (disconnected) return;
    disconnected = error;
    for (const request of pending.values()) request.reject(error);
    pending.clear();
    onClose?.(error);
  }

  child.on('error', (error) => {
    disconnect(
      new Error(
        'code' in error && error.code === 'ENOENT'
          ? 'Codex is not installed or is unavailable on PATH.'
          : 'Could not launch Codex.',
        {
          cause: error,
        },
      ),
    );
  });
  child.stdin.on('error', () => disconnect(new Error('Codex input is unavailable.')));
  const exited = new Promise<void>((resolve) =>
    child.once('close', () => {
      lines.close();
      disconnect(new Error('The Codex process has stopped.'));
      resolve();
    }),
  );

  function send(message: object) {
    if (disconnected) throw disconnected;
    child.stdin.write(JSON.stringify(message) + '\n');
  }

  lines.on('line', (line) => {
    let message: unknown;
    try {
      message = JSON.parse(line);
    } catch {
      disconnect(new Error('Codex sent an invalid protocol frame.'));
      child.kill();
      return;
    }
    if (!isRecord(message)) return;
    if (typeof message.method === 'string') {
      const id =
        typeof message.id === 'number' || typeof message.id === 'string' ? message.id : undefined;
      onEvent?.({ method: message.method, params: message.params, id });
      return;
    }
    if (typeof message.id !== 'number') return;
    const request = pending.get(message.id);
    if (!request) return;
    pending.delete(message.id);
    if (isRecord(message.error)) {
      const detail = typeof message.error.message === 'string' ? message.error.message : '';
      request.reject(new Error(detail || 'Codex rejected the request.'));
    } else {
      request.resolve(message.result);
    }
  });

  async function request(method: string, params: object) {
    if (timedOut)
      throw new Error('Codex stopped responding. Restart the runtime before continuing.');
    const id = nextId++;
    let timer: NodeJS.Timeout | undefined;
    try {
      return await new Promise<unknown>((resolve, reject) => {
        pending.set(id, { resolve, reject });
        timer = setTimeout(() => {
          timedOut = true;
          reject(
            new Error(
              'Codex did not acknowledge the request. Restart the runtime before continuing.',
            ),
          );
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
    clientInfo: { name: 'omuvo', title: 'omuvo', version: manifest.version },
    capabilities: { experimentalApi: true, requestAttestation: false },
  }).then(() => send({ method: 'initialized' }));
  return {
    ready,
    request,
    close,
    reply: (id: RequestId, result: object) => send({ id, result }),
    reject: (id: RequestId, message: string) => send({ id, error: { code: -32601, message } }),
  };
}
