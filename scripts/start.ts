import { spawn, type ChildProcess } from 'node:child_process';
import { mkdtemp, rm } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const projectRoot = fileURLToPath(new URL('../', import.meta.url));

export type RuntimeReady = {
  origin: string;
  controlUrls: [string, string];
  observeUrl: string;
};

export function parseRuntimeReady(line: string): RuntimeReady {
  const value: unknown = JSON.parse(line);
  if (
    typeof value !== 'object' ||
    !value ||
    !('kind' in value) ||
    value.kind !== 'omuvo.runtime.ready' ||
    !('origin' in value) ||
    typeof value.origin !== 'string' ||
    !('controlUrls' in value) ||
    !Array.isArray(value.controlUrls) ||
    value.controlUrls.length !== 2 ||
    !('observeUrl' in value)
  ) {
    throw new Error('Invalid Runtime startup metadata');
  }
  const origin = new URL(value.origin);
  if (
    origin.protocol !== 'http:' ||
    origin.hostname !== '127.0.0.1' ||
    !origin.port ||
    origin.origin !== value.origin
  ) {
    throw new Error('Invalid Runtime loopback origin');
  }
  function accessUrl(input: unknown): string {
    if (typeof input !== 'string') throw new Error('Invalid Runtime access URL');
    const url = new URL(input);
    if (
      url.origin !== origin.origin ||
      url.pathname !== '/connect' ||
      url.username ||
      url.password ||
      url.hash ||
      !url.searchParams.get('token') ||
      [...url.searchParams.keys()].join() !== 'token'
    ) {
      throw new Error('Invalid Runtime access URL');
    }
    return url.href;
  }
  const [first, second] = value.controlUrls as unknown[];
  const controlUrls: [string, string] = [accessUrl(first), accessUrl(second)];
  const observeUrl = accessUrl(value.observeUrl);
  if (new Set([...controlUrls, observeUrl]).size !== 3) {
    throw new Error('Invalid Runtime access URLs');
  }
  return { origin: origin.origin, controlUrls, observeUrl };
}

export function manageChild(child: ChildProcess) {
  const closed = new Promise<{
    code: number | null;
    signal: NodeJS.Signals | null;
    failed: boolean;
  }>((resolve) => {
    child.once('error', () => resolve({ code: null, signal: null, failed: true }));
    child.once('close', (code, signal) => resolve({ code, signal, failed: false }));
  });
  let stopping: Promise<void> | undefined;
  function stop() {
    stopping ??= (async () => {
      if (child.pid && child.exitCode === null && child.signalCode === null) child.kill('SIGTERM');
      const force = setTimeout(() => {
        if (child.pid && child.exitCode === null && child.signalCode === null)
          child.kill('SIGKILL');
      }, 5_000);
      try {
        await closed;
      } finally {
        clearTimeout(force);
      }
    })();
    return stopping;
  }
  return { child, closed, stop };
}

function startupLine(child: ChildProcess): Promise<string> {
  const stdout = child.stdout;
  if (!stdout) throw new Error('Runtime startup pipe is unavailable');
  return new Promise((resolve, reject) => {
    const parts: Buffer[] = [];
    let size = 0;
    const timer = setTimeout(() => fail(), 30_000);
    const stopped = () => fail();

    function finish() {
      clearTimeout(timer);
      stdout?.off('data', receive);
      stdout?.off('end', stopped);
      stdout?.off('error', stopped);
      stdout?.resume();
      child.off('error', stopped);
    }

    function fail() {
      finish();
      reject(
        new Error('Runtime did not return startup information. Build and check the Rust Runtime.'),
      );
    }

    function receive(chunk: Buffer) {
      const newline = chunk.indexOf(10);
      const part = newline === -1 ? chunk : chunk.subarray(0, newline);
      size += part.length;
      if (size > 8_192) {
        fail();
        return;
      }
      parts.push(part);
      if (newline !== -1) {
        finish();
        resolve(Buffer.concat(parts).toString('utf8'));
      }
    }

    stdout.on('data', receive);
    stdout.once('end', stopped);
    stdout.once('error', stopped);
    child.once('error', stopped);
  });
}

function runtimeBinaryPath(): string {
  const profile = process.env.OMUVO_RUNTIME_PROFILE ?? 'debug';
  if (profile !== 'debug' && profile !== 'release') {
    throw new Error('OMUVO_RUNTIME_PROFILE must be debug or release');
  }
  return join(
    projectRoot,
    'target',
    profile,
    process.platform === 'win32' ? 'omuvo-runtime.exe' : 'omuvo-runtime',
  );
}

export async function startRustRuntime(
  options: {
    binary?: string;
    webRoot?: string;
    env?: NodeJS.ProcessEnv;
    args?: string[];
    quiet?: boolean;
    onSpawn?: (runtime: ReturnType<typeof manageChild>) => void;
  } = {},
) {
  const executable = options.binary ?? process.env.OMUVO_RUNTIME_BINARY ?? runtimeBinaryPath();
  const runtime = manageChild(
    spawn(
      executable,
      [
        '--web-root',
        options.webRoot ?? join(projectRoot, 'apps/web/dist'),
        '--ready-json',
        ...(options.args ?? []),
      ],
      {
        cwd: projectRoot,
        env: options.env,
        stdio: ['ignore', 'pipe', options.quiet ? 'ignore' : 'inherit'],
      },
    ),
  );
  options.onSpawn?.(runtime);
  try {
    const line = await startupLine(runtime.child);
    try {
      return { ...runtime, ready: parseRuntimeReady(line) };
    } catch {
      throw new Error('Runtime returned invalid startup information');
    }
  } catch (error) {
    await runtime.stop();
    throw error;
  }
}

export function electronPath(): string {
  const require = createRequire(new URL('../apps/desktop/package.json', import.meta.url));
  const binary: unknown = require('electron');
  if (typeof binary !== 'string') throw new Error('Electron binary path is unavailable');
  return binary;
}

async function run(mode: string | undefined) {
  const web = mode === '--web' || mode === '--runtime';
  if (mode !== undefined && !web) throw new Error('Unknown omuvo launcher mode');

  const profile = web ? undefined : await mkdtemp(join(tmpdir(), 'omuvo-desktop-'));
  let runtime: ReturnType<typeof manageChild> | undefined;
  let desktop: ReturnType<typeof manageChild> | undefined;
  let stopping = false;
  const terminate = () => {
    stopping = true;
    void desktop?.stop();
    void runtime?.stop();
  };
  process.once('SIGINT', terminate);
  process.once('SIGTERM', terminate);
  try {
    const started = await startRustRuntime({
      onSpawn: (process) => {
        runtime = process;
      },
    });
    if (stopping) return;
    if (!profile) {
      process.stdout.write(started.ready.controlUrls[0] + '\n');
      const exit = await started.closed;
      if (!stopping && (exit.code !== 0 || exit.failed))
        throw new Error('The Rust Runtime exited unexpectedly');
      return;
    }
    console.log('omuvo Runtime: ' + started.ready.origin + ' (Ctrl-C to stop)');
    const smoke = process.env.OMUVO_DESKTOP_SMOKE === '1';
    const desktopEntry = fileURLToPath(
      new URL(
        smoke ? './acceptance/desktop-smoke.mjs' : '../apps/desktop/dist/main.js',
        import.meta.url,
      ),
    );
    desktop = manageChild(
      spawn(electronPath(), [desktopEntry], {
        cwd: projectRoot,
        stdio: 'inherit',
        env: {
          ...process.env,
          OMUVO_URL: started.ready.controlUrls[0],
          OMUVO_DESKTOP_PROFILE: profile,
        },
      }),
    );
    const first = await Promise.race([
      desktop.closed.then((exit) => ({ ...exit, name: 'desktop' })),
      started.closed.then((exit) => ({ ...exit, name: 'runtime' })),
    ]);
    if (stopping) return;
    if (first.code !== 0 || first.failed || first.name === 'runtime') {
      throw new Error('omuvo ' + first.name + ' exited unexpectedly');
    }
    if (!smoke) {
      console.log('Desktop closed. Runtime remains available until Ctrl-C.');
      const exit = await started.closed;
      if (!stopping && (exit.code !== 0 || exit.failed))
        throw new Error('The Rust Runtime exited unexpectedly');
    }
  } catch (error) {
    if (!stopping) throw error;
  } finally {
    process.removeListener('SIGINT', terminate);
    process.removeListener('SIGTERM', terminate);
    await Promise.all([desktop?.stop(), runtime?.stop()]);
    if (profile) await rm(profile, { recursive: true, force: true });
  }
}

if (import.meta.main) {
  try {
    await run(process.argv[2]);
  } catch (error) {
    console.error(error instanceof Error ? error.message : 'Cannot launch omuvo');
    process.exitCode = 1;
  }
}
