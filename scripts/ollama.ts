import { spawn } from 'node:child_process';
import { mkdir, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { model, verifyLocalModel } from './ollama-bridge.ts';
import { manageChild, startRustRuntime } from './start.ts';

const projectRoot = fileURLToPath(new URL('../', import.meta.url));
const bridge = fileURLToPath(new URL('ollama-bridge.ts', import.meta.url));
export const offlineProxy = 'http://127.0.0.1:1';

function quote(value: string) {
  return "'" + value.replaceAll("'", "'\\''") + "'";
}

export async function startOllamaWorkbench(cancel: AbortSignal) {
  if (process.platform === 'win32') throw new Error('The Ollama development fixture requires Unix');
  try {
    await verifyLocalModel();
  } catch {
    throw new Error('Start local Ollama on port 11434 with the installed GGUF model ' + model);
  }
  cancel.throwIfAborted();
  const root = await realpath(await mkdtemp(join(tmpdir(), 'omuvo-ollama-')));
  const dispose = () => rm(root, { recursive: true, force: true });
  const home = join(root, 'home');
  const workspace = join(root, 'workspace');
  const webRoot = join(root, 'web');
  let runtime: Awaited<ReturnType<typeof startRustRuntime>> | undefined;
  let stopRuntime: (() => void) | undefined;
  async function close() {
    if (stopRuntime) cancel.removeEventListener('abort', stopRuntime);
    await runtime?.stop();
    await dispose();
  }
  try {
    await Promise.all([mkdir(home), mkdir(workspace)]);
    const env: NodeJS.ProcessEnv = {
      PATH: [
        dirname(process.execPath),
        '/opt/homebrew/bin',
        '/usr/local/bin',
        '/usr/bin',
        '/bin',
      ].join(':'),
      HOME: home,
      TMPDIR: root,
      HTTP_PROXY: offlineProxy,
      HTTPS_PROXY: offlineProxy,
      ALL_PROXY: offlineProxy,
      http_proxy: offlineProxy,
      https_proxy: offlineProxy,
      all_proxy: offlineProxy,
      NO_PROXY: '127.0.0.1,localhost',
      no_proxy: '127.0.0.1,localhost',
    };
    const vite = join(projectRoot, 'apps/web/node_modules/vite/bin/vite.js');
    const build = manageChild(
      spawn(process.execPath, [vite, 'build', '--outDir', webRoot, '--emptyOutDir'], {
        cwd: join(projectRoot, 'apps/web'),
        env: { ...env, VITE_OMUVO_DEV_AGENT: 'ollama' },
        stdio: ['ignore', 'inherit', 'inherit'],
      }),
    );
    const stopBuild = () => {
      void build.stop();
    };
    cancel.addEventListener('abort', stopBuild, { once: true });
    if (cancel.aborted) stopBuild();
    try {
      const exit = await build.closed;
      cancel.throwIfAborted();
      if (exit.code !== 0) throw new Error('Ollama development Web build failed');
    } finally {
      cancel.removeEventListener('abort', stopBuild);
    }
    const shim = join(root, 'development-adapter');
    await writeFile(
      shim,
      '#!/bin/sh\nexec ' + quote(process.execPath) + ' ' + quote(bridge) + '\n',
      {
        mode: 0o700,
      },
    );
    cancel.throwIfAborted();
    runtime = await startRustRuntime({
      webRoot,
      env: { ...env, OMUVO_OLLAMA_WORKSPACE: workspace },
      args: ['--workspace', workspace, '--state-dir', join(root, 'runtime'), '--codex', shim],
      onSpawn: (started) => {
        stopRuntime = () => {
          void started.stop();
        };
        if (cancel.aborted) stopRuntime();
        else cancel.addEventListener('abort', stopRuntime, { once: true });
      },
    });
    return { runtime, close };
  } catch (error) {
    await close();
    throw error;
  }
}

async function run() {
  const cancel = new AbortController();
  const stop = () => cancel.abort();
  process.once('SIGINT', stop);
  process.once('SIGTERM', stop);
  try {
    const workbench = await startOllamaWorkbench(cancel.signal);
    try {
      console.log('Local Ollama development view. Keep the access link private.');
      console.log(workbench.runtime.ready.controlUrls[0]);
      const exit = await workbench.runtime.closed;
      if (!cancel.signal.aborted && exit.code !== 0)
        throw new Error('The development Runtime exited');
    } finally {
      await workbench.close();
    }
  } catch (error) {
    if (!cancel.signal.aborted) throw error;
  } finally {
    process.off('SIGINT', stop);
    process.off('SIGTERM', stop);
  }
}

if (import.meta.main) {
  try {
    await run();
  } catch (error) {
    console.error(error instanceof Error ? error.message : 'Could not start the Ollama workbench');
    process.exitCode = 1;
  }
}
