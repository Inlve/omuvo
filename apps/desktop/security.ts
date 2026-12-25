import { lstatSync } from 'node:fs';
import { isAbsolute } from 'node:path';

export function validateDesktopProfile(profile: string | undefined): string {
  if (!profile || !isAbsolute(profile)) {
    throw new Error('omuvo Desktop requires an absolute isolated profile path');
  }
  if (process.platform !== 'win32') {
    let stats: ReturnType<typeof lstatSync> | undefined;
    try {
      stats = lstatSync(profile);
    } catch (error) {
      if (!(error instanceof Error && 'code' in error && error.code === 'ENOENT')) {
        throw new Error('omuvo Desktop cannot inspect the isolated profile path');
      }
    }
    if (stats) {
      if (stats.isSymbolicLink() || !stats.isDirectory()) {
        throw new Error('omuvo Desktop profile must be a real directory');
      }
      if ((Number(stats.mode) & 0o077) !== 0) {
        throw new Error('omuvo Desktop profile must be private (0700)');
      }
    }
  }
  return profile;
}

export function isAllowedRequest(rawUrl: string, endpoint: URL): boolean {
  const requested = URL.parse(rawUrl);
  if (!requested || requested.username || requested.password) return false;
  const localHttp = requested.protocol === 'http:' && requested.origin === endpoint.origin;
  const localWebSocket =
    requested.protocol === 'ws:' &&
    requested.host === endpoint.host &&
    requested.pathname === '/v1' &&
    !requested.search &&
    !requested.hash;
  return localHttp || localWebSocket;
}

export function isAllowedNavigation(rawUrl: string, endpoint: URL): boolean {
  const requested = URL.parse(rawUrl);
  return Boolean(
    requested && requested.protocol === 'http:' && requested.origin === endpoint.origin,
  );
}
