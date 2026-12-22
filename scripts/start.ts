import { spawn } from 'node:child_process';
import type { ChildProcess } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { startRuntime } from '../apps/runtime/server.ts';

const mode = process.argv[2];
const projectRoot = fileURLToPath(new URL('../', import.meta.url));

if (mode === '--runtime' || mode === '--web') {
  const runtime = await startRuntime({ port: 0 });
  let closing = false;
  const shutdown = async () => {
    if (closing) return;
    closing = true;
    try {
      await runtime.close();
    } finally {
      if (process.connected) process.disconnect();
    }
  };
  const requestShutdown = () => {
    void shutdown().catch((error) => {
      console.error(error instanceof Error ? error.message : String(error));
      process.exitCode = 1;
    });
  };
  process.once('SIGINT', requestShutdown);
  process.once('SIGTERM', requestShutdown);
  process.once('disconnect', requestShutdown);
  process.on('message', (message: unknown) => {
    if (
      typeof message === 'object' &&
      message !== null &&
      'shutdown' in message &&
      message.shutdown === true
    ) {
      requestShutdown();
    }
  });
  if (process.send) process.send({ url: runtime.url });
  else process.stdout.write(`${runtime.url}\n`);
} else {
  await openDesktop();
}

async function openDesktop() {
  const profile = await mkdtemp(join(tmpdir(), 'omuvo-desktop-'));
  let runtime: ChildProcess | undefined;
  let desktop: ChildProcess | undefined;
  let desktopClosed: Promise<number | null> | undefined;
  let runtimeClosed: Promise<number | null> | undefined;
  let stopping = false;
  const terminate = () => {
    if (stopping) return;
    stopping = true;
    desktop?.kill();
    if (runtime?.connected) {
      const child = runtime;
      child.send({ shutdown: true }, (error) => {
        if (error && child.exitCode === null && child.signalCode === null) child.kill();
      });
    }
  };
  process.once('SIGINT', terminate);
  process.once('SIGTERM', terminate);
  try {
    const require = createRequire(new URL('../apps/desktop/package.json', import.meta.url));
    const binary: unknown = require('electron');
    if (typeof binary !== 'string') throw new Error('Electron binary path is unavailable');
    if (stopping) return;
    runtime = spawn(process.execPath, [fileURLToPath(import.meta.url), '--runtime'], {
      cwd: projectRoot,
      stdio: ['ignore', 'inherit', 'inherit', 'ipc'],
    });
    runtimeClosed = waitForExit(runtime, 'exit');
    const ready: unknown = await Promise.race([
      once(runtime, 'message').then(([message]: unknown[]) => message),
      runtimeClosed.then((code) => {
        throw new Error(`Runtime exited before startup (${code})`);
      }),
    ]);
    if (
      typeof ready !== 'object' ||
      ready === null ||
      !('url' in ready) ||
      typeof ready.url !== 'string'
    ) {
      throw new Error('Runtime returned an invalid URL');
    }
    if (runtime.exitCode !== null || runtime.signalCode !== null)
      throw new Error('Runtime stopped during startup');
    console.log(`omuvo Runtime: ${new URL(ready.url).origin} (Ctrl-C to stop)`);
    desktop = spawn(
      binary,
      [fileURLToPath(new URL('../apps/desktop/dist/main.js', import.meta.url))],
      {
        cwd: projectRoot,
        stdio: 'inherit',
        env: { ...process.env, OMUVO_URL: ready.url, OMUVO_DESKTOP_PROFILE: profile },
      },
    );
    desktopClosed = waitForExit(desktop, 'close');
    const first = await Promise.race([
      desktopClosed.then((code) => ({ process: 'desktop', code })),
      runtimeClosed.then((code) => ({ process: 'runtime', code })),
    ]);
    if (first.code) throw new Error(`omuvo ${first.process} exited (${first.code})`);
    if (
      first.process === 'desktop' &&
      !stopping &&
      process.env.OMUVO_DESKTOP_SMOKE !== '1' &&
      runtime.exitCode === null &&
      runtime.signalCode === null
    ) {
      console.log('Desktop closed. Runtime remains available until Ctrl-C.');
      await runtimeClosed;
    }
  } finally {
    terminate();
    await Promise.allSettled([desktopClosed, runtimeClosed]);
    await rm(profile, { recursive: true, force: true });
  }
}

function waitForExit(child: ChildProcess, event: 'exit' | 'close'): Promise<number | null> {
  return once(child, event).then(([code]: unknown[]) => (typeof code === 'number' ? code : null));
}
