import { createServer } from 'node:http';
import type { IncomingMessage, ServerResponse } from 'node:http';
import { randomBytes, timingSafeEqual } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { extname, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createCodexHost, HostError } from '@omuvo/host';
import type { SessionSnapshot } from '@omuvo/protocol';

const LOOPBACK = '127.0.0.1';
const DIST = fileURLToPath(new URL('../web/dist/', import.meta.url));
const BODY_LIMIT = 128_000;
const MIME = new Map([
  ['.html', 'text/html; charset=utf-8'],
  ['.css', 'text/css; charset=utf-8'],
  ['.js', 'text/javascript; charset=utf-8'],
  ['.png', 'image/png'],
  ['.svg', 'image/svg+xml'],
  ['.woff2', 'font/woff2'],
]);
const HEADERS = {
  'Cache-Control': 'no-store',
  'Referrer-Policy': 'no-referrer',
  'X-Content-Type-Options': 'nosniff',
  'Content-Security-Policy':
    "default-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; img-src 'self' data:; connect-src 'self'",
};

function sendJson(response: ServerResponse, data: object, status = 200) {
  response.writeHead(status, { ...HEADERS, 'Content-Type': 'application/json; charset=utf-8' });
  response.end(JSON.stringify(data));
}

function error(status: number, code: string, message: string) {
  return new HostError(status, code, message);
}

async function readPayload(request: IncomingMessage): Promise<Record<string, unknown>> {
  if (!/^application\/json(?:\s*;|$)/i.test(request.headers['content-type'] ?? '')) {
    throw error(415, 'invalid_content_type', '请求必须使用 application/json。');
  }
  let size = 0;
  const chunks: Buffer[] = [];
  for await (const chunk of request as AsyncIterable<unknown>) {
    if (!Buffer.isBuffer(chunk)) throw error(400, 'invalid_json', '请求内容不是有效对象。');
    size += chunk.byteLength;
    if (size > BODY_LIMIT) throw error(413, 'payload_too_large', '请求太大。');
    chunks.push(chunk);
  }
  if (!size) return {};
  try {
    const parsed: unknown = JSON.parse(Buffer.concat(chunks).toString('utf8'));
    if (!isRecord(parsed)) throw new Error();
    return parsed;
  } catch {
    throw error(400, 'invalid_json', '请求内容不是有效对象。');
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function checkOrigin(request: IncomingMessage, origin: string) {
  const { host, origin: source, 'sec-fetch-site': fetchSite } = request.headers;
  if (
    host !== new URL(origin).host ||
    (source && source !== origin) ||
    (fetchSite && fetchSite !== 'same-origin' && fetchSite !== 'none')
  ) {
    throw error(403, 'invalid_origin', '此请求不来自当前本机工作台。');
  }
  if (request.method === 'POST' && source !== origin) {
    throw error(403, 'invalid_origin', '修改会话的请求需要本机工作台来源。');
  }
}

async function sendAsset(response: ServerResponse, rawPath: string) {
  const path = rawPath === '/' ? 'index.html' : decodeURIComponent(rawPath.slice(1));
  const asset = resolve(DIST, path);
  const type = MIME.get(extname(asset));
  if (!asset.startsWith(resolve(DIST) + sep) || !type) {
    throw error(404, 'not_found', '找不到页面资源。');
  }
  try {
    const bytes = await readFile(asset);
    response.writeHead(200, { ...HEADERS, 'Content-Type': type });
    response.end(bytes);
  } catch (cause) {
    if (!isRecord(cause) || (cause.code !== 'ENOENT' && cause.code !== 'EISDIR')) throw cause;
    throw error(404, 'asset_missing', '找不到页面资源。请先构建 Web 界面。');
  }
}

function streamSnapshot(response: ServerResponse, snapshot: SessionSnapshot) {
  if (response.destroyed || response.writableEnded) return;
  if (response.writableLength > 256_000) {
    response.destroy();
    return;
  }
  response.write('data: ' + JSON.stringify(snapshot) + '\n\n');
}

interface RuntimeOptions {
  port?: number;
  codexExecutable?: string;
  env?: NodeJS.ProcessEnv;
}

export async function startRuntime({
  port = 0,
  codexExecutable,
  env = process.env,
}: RuntimeOptions = {}) {
  const subscribers = new Map<string, Set<ServerResponse>>();
  const pendingUpdates = new Map<string, { snapshot: SessionSnapshot; timer: NodeJS.Timeout }>();
  const entryToken = randomBytes(32).toString('base64url');
  const cookieToken = randomBytes(32).toString('base64url');
  let entryClaimed = false;
  const host = createCodexHost({
    cwd: env.HOME || homedir(),
    env,
    executable: codexExecutable,
    publish(id, snapshot) {
      if (!subscribers.has(id)) return;
      const queued = pendingUpdates.get(id);
      if (queued) {
        queued.snapshot = snapshot;
        return;
      }
      pendingUpdates.set(id, {
        snapshot,
        timer: setTimeout(() => {
          const latest = pendingUpdates.get(id);
          pendingUpdates.delete(id);
          if (latest) {
            for (const response of subscribers.get(id) ?? [])
              streamSnapshot(response, latest.snapshot);
          }
        }, 25),
      });
    },
  });
  let origin: string;
  let closing: Promise<void> | undefined;
  const server = createServer((request, response) => {
    void route(request, response).catch((failure) => {
      if (response.headersSent || response.destroyed) {
        response.destroy();
        return;
      }
      if (failure instanceof HostError)
        sendJson(response, { error: failure.message, code: failure.code }, failure.status);
      else sendJson(response, { error: '本机运行服务遇到错误。', code: 'runtime_error' }, 500);
    });
  });

  async function route(request: IncomingMessage, response: ServerResponse) {
    checkOrigin(request, origin);
    const uri = new URL(request.url ?? '/', origin);
    const path = uri.pathname;
    const method = request.method;
    const cookieName = 'omuvo-' + new URL(origin).port;
    if (
      path === '/connect' &&
      method === 'GET' &&
      !entryClaimed &&
      matches(uri.searchParams.get('token'), entryToken)
    ) {
      entryClaimed = true;
      response.writeHead(303, {
        ...HEADERS,
        Location: '/',
        'Set-Cookie': cookieName + '=' + cookieToken + '; Path=/; HttpOnly; SameSite=Strict',
      });
      response.end();
      return;
    }
    const cookie = request.headers.cookie
      ?.split(';')
      .map((value) => value.trim())
      .find((value) => value.startsWith(cookieName + '='))
      ?.slice(cookieName.length + 1);
    if (!matches(cookie, cookieToken))
      throw error(401, 'access_denied', '请从启动器打开本机工作台。');
    if (path === '/api/status' && method === 'GET') return sendJson(response, await host.status());
    if (path === '/api/sessions') {
      if (method === 'GET') {
        return sendJson(
          response,
          await host.list({
            archived: uri.searchParams.get('archived') === 'true',
            cursor: uri.searchParams.get('cursor') || null,
          }),
        );
      }
      if (method === 'POST') {
        await readPayload(request);
        return sendJson(response, await host.create(), 201);
      }
    }
    const session = path.match(/^\/api\/sessions\/([^/]+)(?:\/([^/]+))?$/);
    if (session?.[1]) {
      const [, id, action] = session;
      if (method === 'GET' && !action) return sendJson(response, await host.detail(id));
      if (method === 'GET' && action === 'events') {
        const snapshot = await host.detail(id);
        if (response.destroyed) return;
        response.writeHead(200, {
          ...HEADERS,
          'Content-Type': 'text/event-stream; charset=utf-8',
          'X-Accel-Buffering': 'no',
        });
        const set = subscribers.get(id) ?? new Set<ServerResponse>();
        subscribers.set(id, set);
        set.add(response);
        streamSnapshot(response, snapshot);
        const heartbeat = setInterval(() => response.write(': heartbeat\n\n'), 15_000);
        response.once('close', () => {
          clearInterval(heartbeat);
          set.delete(response);
          if (!set.size) subscribers.delete(id);
        });
        return;
      }
      if (method === 'POST' && action === 'send') {
        const { text } = await readPayload(request);
        if (typeof text !== 'string' || !text.trim() || text.length > 64_000) {
          throw error(400, 'invalid_message', '请输入不超过 64,000 字的消息。');
        }
        return sendJson(response, await host.send(id, text));
      }
      if (method === 'POST' && action === 'stop') {
        await readPayload(request);
        return sendJson(response, await host.stop(id));
      }
      if (method === 'POST' && action === 'respond') {
        return sendJson(response, await host.respond(id, await readPayload(request)));
      }
    }
    if (method === 'GET' && !path.startsWith('/api/')) return sendAsset(response, path);
    throw error(404, 'not_found', '找不到请求的操作。');
  }

  await new Promise<void>((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, LOOPBACK, () => {
      server.off('error', reject);
      resolve();
    });
  });
  const address = server.address();
  if (!address || typeof address === 'string')
    throw new Error('Runtime did not bind a TCP address.');
  origin = 'http://' + LOOPBACK + ':' + address.port;
  return {
    url: origin + '/connect?token=' + entryToken,
    close() {
      for (const entry of pendingUpdates.values()) clearTimeout(entry.timer);
      pendingUpdates.clear();
      closing ??= Promise.all([
        new Promise<void>((resolve) => {
          server.close(() => resolve());
          server.closeAllConnections();
        }),
        host.close(),
      ]).then(() => undefined);
      return closing;
    },
  };
}

function matches(input: unknown, expected: string) {
  if (typeof input !== 'string' || !/^[A-Za-z\d_-]{43}$/.test(input)) return false;
  return timingSafeEqual(Buffer.from(input), Buffer.from(expected));
}
