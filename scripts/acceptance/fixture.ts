import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { once } from 'node:events';
import { copyFile, chmod, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { createServer, type ServerResponse } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { type TestContext } from 'node:test';
import { fileURLToPath } from 'node:url';
import { chromium, type Browser, type Page } from 'playwright-core';

import { electronPath, manageChild, startRustRuntime } from '../start.ts';
import { installClaudeFixture } from './claude-model.ts';
import { installPidWrapper } from './native-process.ts';
import { installPiFixture } from './pi-model.ts';

const proxy = 'http://127.0.0.1:1';
const workspace = fileURLToPath(new URL('../../', import.meta.url));

async function debuggingOrigin(child: ChildProcess): Promise<string> {
  if (!child.stderr) throw new Error('Electron debugging pipe unavailable');
  const lines = createInterface({ input: child.stderr });
  const deadline = AbortSignal.timeout(15_000);
  deadline.addEventListener('abort', () => lines.close(), { once: true });
  try {
    for await (const line of lines) {
      const port = /^DevTools listening on ws:\/\/127\.0\.0\.1:([0-9]+)\//u.exec(line)?.[1];
      if (port) return 'http://127.0.0.1:' + port;
    }
    throw new Error('Could not attach to the isolated Electron workbench');
  } finally {
    lines.close();
    child.stderr.resume();
  }
}

async function initialWorkbench(browser: Browser): Promise<Page> {
  const existing = browser.contexts().flatMap((context) => context.pages())[0];
  return existing ?? browser.contexts()[0].waitForEvent('page', { timeout: 15_000 });
}

async function installModelFixture(
  root: string,
  cleanup: Array<() => Promise<unknown>>,
  signals: { count: number; stream?: ReturnType<typeof streamModelReply> },
) {
  const server = createServer(async (request, response) => {
    for await (const _chunk of request) {
    }
    if (request.method !== 'POST' || !request.url?.startsWith('/v1/responses')) {
      response.writeHead(404).end();
      return;
    }
    signals.count += 1;
    signals.stream = streamModelReply(response);
  });
  server.listen(0, '127.0.0.1');
  cleanup.push(
    () =>
      new Promise<void>((resolve) => {
        server.closeAllConnections();
        server.close(() => resolve());
      }),
  );
  await once(server, 'listening');
  const address = server.address();
  assert.ok(address && typeof address !== 'string');
  await writeFile(
    join(root, 'config.toml'),
    [
      'model = "fixture"',
      'model_provider = "fixture"',
      'web_search = "disabled"',
      'check_for_update_on_startup = false',
      '[analytics]',
      'enabled = false',
      '[model_providers.fixture]',
      'name = "Loopback fixture"',
      'base_url = "http://127.0.0.1:' + address.port + '/v1"',
      'wire_api = "responses"',
      'requires_openai_auth = false',
      'stream_max_retries = 0',
      'request_max_retries = 0',
    ].join('\n'),
  );
}

function streamModelReply(response: ServerResponse) {
  const initial = 'Native acceptance response with **Markdown**.';
  let text = initial;
  const item = {
    id: 'acceptance-output',
    type: 'message',
    role: 'assistant',
    status: 'completed',
    content: [{ type: 'output_text', text: initial, annotations: [] }],
  };
  const result = {
    id: 'acceptance-model-response',
    object: 'response',
    created_at: 1,
    status: 'completed',
    model: 'fixture',
    output: [item],
    usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 },
  };
  const send = (payload: object) => response.write('data: ' + JSON.stringify(payload) + '\n\n');
  response.writeHead(200, { 'Content-Type': 'text/event-stream' });
  send({ type: 'response.created', response: { ...result, status: 'in_progress', output: [] } });
  send({
    type: 'response.output_item.added',
    output_index: 0,
    item: { ...item, content: [], status: 'in_progress' },
  });
  send({
    type: 'response.output_text.delta',
    item_id: item.id,
    output_index: 0,
    content_index: 0,
    delta: initial,
  });
  return {
    append(delta: string) {
      text += delta;
      send({
        type: 'response.output_text.delta',
        item_id: item.id,
        output_index: 0,
        content_index: 0,
        delta,
      });
    },
    complete() {
      const updated = { ...item, content: [{ ...item.content[0], text }] };
      send({ type: 'response.output_item.done', output_index: 0, item: updated });
      send({ type: 'response.completed', response: { ...result, output: [updated] } });
      response.end('data: [DONE]\n\n');
    },
  };
}

export async function installScriptedCodex(
  executable: string,
  directory: string,
  journal: string,
  history = false,
  composer = false,
) {
  const source = await readFile(new URL('scripted-codex.mjs', import.meta.url), 'utf8');
  await writeFile(
    executable,
    source
      .replace('__OMUVO_WORKSPACE__', JSON.stringify(directory))
      .replace('__OMUVO_TEST_JOURNAL__', JSON.stringify(journal))
      .replace('__OMUVO_READING_HISTORY__', JSON.stringify(history))
      .replace('__OMUVO_TEST_COMPOSER__', JSON.stringify(composer)),
    { mode: 0o700 },
  );
}

type ClaudeFixtureSetup = (paths: {
  root: string;
  workspace: string;
  claudeHome: string;
  cleanup: Array<() => Promise<unknown>>;
}) => Promise<{
  controlsFile: string;
  countRequests: () => number;
  environment: NodeJS.ProcessEnv;
}>;

export async function bootstrap(
  context: TestContext,
  mode: 'native' | 'scripted' | 'claude' | 'pi' | 'activity' | 'reading' | 'composer',
  setupClaude?: ClaudeFixtureSetup,
) {
  const root = await mkdtemp(join(tmpdir(), 'omuvo-desktop-web-'));
  const cleanup: Array<() => Promise<unknown>> = [() => rm(root, { recursive: true, force: true })];
  context.after(async () => {
    for (const dispose of cleanup.reverse()) await dispose().catch(() => {});
  });
  const home = join(root, 'home');
  const codexHome = join(home, 'codex');
  const workingDirectory = join(root, 'project');
  const profile = join(root, 'electron');
  const journal = join(root, 'journal');
  const savedCode = join(root, 'saved-code.txt');
  const piAgent = join(home, 'pi-agent');
  const piSessions = join(piAgent, 'sessions');
  const piPids = join(root, 'pi-pids');
  await Promise.all([
    mkdir(codexHome, { recursive: true }),
    mkdir(workingDirectory),
    mkdir(profile),
  ]);
  const env: NodeJS.ProcessEnv = {
    PATH: [
      dirname(process.execPath),
      '/opt/homebrew/bin',
      '/usr/local/bin',
      '/usr/bin',
      '/bin',
    ].join(':'),
    HOME: home,
    CODEX_HOME: codexHome,
    TMPDIR: root,
    DISPLAY: process.env.DISPLAY,
    WAYLAND_DISPLAY: process.env.WAYLAND_DISPLAY,
    XAUTHORITY: process.env.XAUTHORITY,
    HTTP_PROXY: proxy,
    HTTPS_PROXY: proxy,
    ALL_PROXY: proxy,
    http_proxy: proxy,
    https_proxy: proxy,
    all_proxy: proxy,
    no_proxy: '127.0.0.1,localhost',
    NO_PROXY: '127.0.0.1,localhost',
  };
  const model: { count: number; stream?: ReturnType<typeof streamModelReply> } = { count: 0 };
  let executable = process.env.OMUVO_TEST_CODEX ?? 'codex';
  if (mode === 'native') {
    await installModelFixture(codexHome, cleanup, model);
  } else {
    executable = join(root, 'fixture-codex');
    await installScriptedCodex(
      executable,
      workingDirectory,
      journal,
      mode === 'reading',
      mode === 'composer',
    );
  }
  const claudeHome = join(home, '.claude');
  const claudePids = join(root, 'claude-pids');
  let controlsFile: string | undefined;
  let claudeEnvironment: NodeJS.ProcessEnv | undefined;
  const args = [
    '--workspace',
    workingDirectory,
    '--state-dir',
    join(root, 'runtime'),
    '--codex',
    executable,
  ];
  if (mode === 'claude') {
    await mkdir(claudeHome);
    const wrapper = join(root, 'tracked-claude');
    await installPidWrapper(
      wrapper,
      process.env.OMUVO_TEST_CLAUDE ?? 'claude',
      claudePids,
      '--print|-p',
    );
    const prepared = await setupClaude?.({
      root,
      workspace: workingDirectory,
      claudeHome,
      cleanup,
    });
    controlsFile = prepared?.controlsFile;
    claudeEnvironment = prepared?.environment;
    const countRequests =
      prepared?.countRequests ?? (await installClaudeFixture(claudeHome, cleanup));
    context.after(() => context.diagnostic('Local Claude fixture requests: ' + countRequests()));
    args.push('--claude', wrapper);
  }
  let piRequests: Awaited<ReturnType<typeof installPiFixture>> = [];
  if (mode === 'pi') {
    piRequests = await installPiFixture(piAgent, cleanup);
    const wrapper = join(root, 'tracked-pi');
    await installPidWrapper(wrapper, process.env.OMUVO_TEST_PI ?? 'pi', piPids, '--mode');
    args.push('--pi', wrapper);
  }
  if (mode === 'activity' || mode === 'composer') {
    const fixtures = [
      {
        name: 'pi',
        source: '../../crates/runtime/tests/fixtures/conformance-pi.mjs',
      },
    ];
    if (mode === 'activity') {
      fixtures.push({ name: 'claude', source: '../../crates/adapters/claude/fixtures/claude.mjs' });
    }
    await Promise.all([mkdir(claudeHome), mkdir(piSessions, { recursive: true })]);
    for (const { name, source } of fixtures) {
      const executable = join(root, `fixture-${name}.mjs`);
      await copyFile(new URL(source, import.meta.url), executable);
      await chmod(executable, 0o700);
      args.push(`--${name}`, executable);
    }
    env.CLAUDE_CONFIG_DIR = claudeHome;
    env.PI_CODING_AGENT_DIR = piAgent;
    env.PI_CODING_AGENT_SESSION_DIR = piSessions;
  }
  async function boot() {
    const started = await startRustRuntime({
      binary: process.env.OMUVO_TEST_RUNTIME,
      env:
        mode === 'claude'
          ? {
              ...env,
              CLAUDE_CONFIG_DIR: claudeHome,
              DISABLE_NONESSENTIAL_TRAFFIC: '1',
              MAX_THINKING_TOKENS: '0',
              CLAUDE_CODE_MAX_OUTPUT_TOKENS: '1024',
              ...(controlsFile ? { OMUVO_CLAUDE_CONTROLS: controlsFile } : {}),
              ...claudeEnvironment,
            }
          : mode === 'pi'
            ? { ...env, PI_CODING_AGENT_DIR: piAgent }
            : env,
      args,
      quiet: true,
    });
    cleanup.push(started.stop);
    return started;
  }
  const runtime = await boot();
  let allowedOrigin = runtime.ready.origin;

  async function launchDesktop(url: string) {
    const desktop = manageChild(
      spawn(electronPath(), [fileURLToPath(new URL('electron.mjs', import.meta.url))], {
        cwd: workspace,
        stdio: ['ignore', 'ignore', 'pipe'],
        env: {
          ...env,
          OMUVO_URL: url,
          OMUVO_DESKTOP_PROFILE: profile,
          OMUVO_TEST_SAVE_DIRECTORY: root,
        },
      }),
    );
    cleanup.push(desktop.stop);
    const browser = await chromium.connectOverCDP(await debuggingOrigin(desktop.child), {
      timeout: 15_000,
    });
    cleanup.push(() => browser.close());
    const page = await initialWorkbench(browser);
    await ready(page);
    return { page, stop: desktop.stop };
  }
  let desktop = await launchDesktop(runtime.ready.controlUrls[1]);

  const chrome = await chromium.launch({
    ...(process.env.OMUVO_TEST_CHROME
      ? { executablePath: process.env.OMUVO_TEST_CHROME }
      : { channel: 'chrome' }),
    headless: false,
    chromiumSandbox: true,
    env,
    args: [
      '--use-mock-keychain',
      '--disable-notifications',
      '--disable-background-networking',
      '--disable-component-update',
      '--disable-sync',
      '--proxy-server=' + proxy,
      '--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1',
    ],
  });
  cleanup.push(() => chrome.close());
  const chromeController = await chrome.newContext();
  const chromeObserver = await chrome.newContext();
  await Promise.all(
    [chromeController, chromeObserver].map((scope) =>
      scope.route('**/*', (route) => {
        const url = new URL(route.request().url());
        return url.origin === allowedOrigin ? route.continue() : route.abort('blockedbyclient');
      }),
    ),
  );
  return {
    runtime,
    claudeHome,
    claudePids,
    piAgent,
    piPids,
    piSessions,
    piRequests,
    restart: async () => {
      await desktop.stop();
      await runtime.stop();
      const next = await boot();
      allowedOrigin = next.ready.origin;
      return {
        ...next,
        relaunchDesktop: async () => {
          desktop = await launchDesktop(next.ready.controlUrls[1]);
          return desktop.page;
        },
      };
    },
    desktopPage: desktop.page,
    chromePage: await chromeController.newPage(),
    observerPage: await chromeObserver.newPage(),
    journal,
    model,
    savedCode,
  };
}

export async function ready(page: Page) {
  page.setDefaultTimeout(12_000);
  await page.locator('[data-runtime-state="connected"]').waitFor();
}

export async function open(page: Page, url: string) {
  try {
    await page.goto(url, { waitUntil: 'domcontentloaded', timeout: 12_000 });
  } catch {
    throw new Error('Could not open the isolated Runtime view');
  }
  await ready(page);
}
