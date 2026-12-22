import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { startRuntime } from '../apps/runtime/server.mjs';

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
    void shutdown().catch(error => {
      console.error(error.message);
      process.exitCode = 1;
    });
  };
  process.once('SIGINT', requestShutdown);
  process.once('SIGTERM', requestShutdown);
  process.once('disconnect', requestShutdown);
  process.on('message', message => {
    if (message?.shutdown) requestShutdown();
  });
  if (process.send) process.send({ url: runtime.url });
  else process.stdout.write(`${runtime.url}\n`);
} else {
  await openDesktop();
}

async function openDesktop() {
  const options = { cwd: projectRoot, stdio: 'inherit' };
  const profile = await mkdtemp(join(tmpdir(), 'omuvo-desktop-'));
  let runtime;
  let desktop;
  let desktopClosed;
  let runtimeClosed;
  let stopping = false;
  const terminate = () => {
    if (stopping) return;
    stopping = true;
    desktop?.kill();
    if (runtime?.connected) runtime.send({ shutdown: true }, error => {
      if (error && runtime.exitCode === null && runtime.signalCode === null) runtime.kill();
    });
  };
  process.once('SIGINT', terminate);
  process.once('SIGTERM', terminate);
  try {
    const { default: binary } = await import('electron');
    if (stopping) return;
    runtime = spawn(process.execPath, [fileURLToPath(import.meta.url), '--runtime'], {
      ...options,
      stdio: ['ignore', 'inherit', 'inherit', 'ipc'],
    });
    runtimeClosed = once(runtime, 'exit');
    const [ready] = await Promise.race([
      once(runtime, 'message'),
      runtimeClosed.then(([code]) => { throw new Error(`Runtime exited before startup (${code})`); }),
    ]);
    if (typeof ready?.url !== 'string') throw new Error('Runtime returned an invalid URL');
    if (runtime.exitCode !== null || runtime.signalCode !== null) throw new Error('Runtime stopped during startup');
    console.log(`omuvo Runtime: ${new URL(ready.url).origin} (Ctrl-C to stop)`);
    desktop = spawn(binary, [fileURLToPath(new URL('../apps/desktop/main.mjs', import.meta.url))], {
      ...options,
      env: { ...process.env, OMUVO_URL: ready.url, OMUVO_DESKTOP_PROFILE: profile },
    });
    desktopClosed = once(desktop, 'close');
    const first = await Promise.race([
      desktopClosed.then(([code]) => ({ process: 'desktop', code })),
      runtimeClosed.then(([code]) => ({ process: 'runtime', code })),
    ]);
    if (first.code) throw new Error(`omuvo ${first.process} exited (${first.code})`);
    if (first.process === 'desktop' && !stopping && process.env.OMUVO_DESKTOP_SMOKE !== '1' && runtime.exitCode === null && runtime.signalCode === null) {
      console.log('Desktop closed. Runtime remains available until Ctrl-C.');
      await runtimeClosed;
    }
  } finally {
    terminate();
    await Promise.allSettled([desktopClosed, runtimeClosed]);
    await rm(profile, { recursive: true, force: true });
  }
}
