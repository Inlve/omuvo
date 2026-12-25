import assert from 'node:assert/strict';
import { chmod, mkdtemp, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { isAllowedNavigation, isAllowedRequest, validateDesktopProfile } from '../security.ts';

test('request and navigation checks fail closed on malformed or cross-origin URLs', () => {
  const endpoint = new URL('http://127.0.0.1:43210');

  assert.equal(isAllowedRequest('http://127.0.0.1:43210/', endpoint), true);
  assert.equal(isAllowedRequest('http://127.0.0.1:43210/assets/app.js', endpoint), true);
  assert.equal(isAllowedRequest('ws://127.0.0.1:43210/v1', endpoint), true);
  assert.equal(isAllowedRequest('ws://127.0.0.1:43210/v1?x=1', endpoint), false);
  assert.equal(isAllowedRequest('ws://127.0.0.1:43210/other', endpoint), false);
  assert.equal(isAllowedRequest('http://user:pass@127.0.0.1:43210/', endpoint), false);
  assert.equal(isAllowedRequest('https://example.com/', endpoint), false);
  assert.equal(isAllowedRequest('not-a-valid-url', endpoint), false);

  assert.equal(isAllowedNavigation('http://127.0.0.1:43210/', endpoint), true);
  assert.equal(isAllowedNavigation('https://example.com/', endpoint), false);
  assert.equal(isAllowedNavigation('ws://127.0.0.1:43210/v1', endpoint), false);
  assert.equal(isAllowedNavigation('not-a-valid-url', endpoint), false);
});

test('validateDesktopProfile requires an absolute private non-symlink directory', async (context) => {
  const root = await mkdtemp(join(tmpdir(), 'omuvo-desktop-profile-'));
  context.after(() => rm(root, { recursive: true, force: true }));

  assert.throws(() => validateDesktopProfile(undefined));
  assert.throws(() => validateDesktopProfile('relative/profile'));

  const missing = join(root, 'new-profile');
  assert.equal(validateDesktopProfile(missing), missing);

  if (process.platform !== 'win32') {
    const privateDir = await mkdtemp(join(root, 'private-'));
    await chmod(privateDir, 0o700);
    assert.equal(validateDesktopProfile(privateDir), privateDir);

    const openDir = await mkdtemp(join(root, 'open-'));
    await chmod(openDir, 0o755);
    assert.throws(() => validateDesktopProfile(openDir));

    const file = join(root, 'file');
    await writeFile(file, 'x');
    assert.throws(() => validateDesktopProfile(file));

    const link = join(root, 'link');
    await symlink(privateDir, link);
    assert.throws(() => validateDesktopProfile(link));
  }
});
