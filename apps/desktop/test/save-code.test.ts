import assert from 'node:assert/strict';
import { mkdtemp, readFile, rm, symlink } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { saveCodeToSelectedFile } from '../save-code.ts';

test('only writes to the native selection, refuses overwrite and cancels safely', async (context) => {
  const directory = await mkdtemp(join(tmpdir(), 'omuvo-test-save-code-'));
  context.after(() => rm(directory, { recursive: true, force: true }));
  const path = join(directory, 'snippet.txt');
  const cancelledPath = join(directory, 'cancelled.txt');
  const cancelled = await saveCodeToSelectedFile({
    text: 'code',
    select: async () => ({ canceled: true, filePath: cancelledPath }),
    isAuthorized: () => true,
  });
  assert.equal(cancelled, 'cancelled');
  await assert.rejects(readFile(cancelledPath), { code: 'ENOENT' });
  const select = async () => ({ canceled: false, filePath: path });
  assert.equal(
    await saveCodeToSelectedFile({ text: 'code', select, isAuthorized: () => true }),
    'succeeded',
  );
  assert.equal(
    await saveCodeToSelectedFile({ text: 'overwrite', select, isAuthorized: () => true }),
    'failed',
  );
  assert.equal(await readFile(path, 'utf8'), 'code');
  if (process.platform !== 'win32') {
    const link = join(directory, 'link.txt');
    await symlink(path, link);
    assert.equal(
      await saveCodeToSelectedFile({
        text: 'through link',
        select: async () => ({ canceled: false, filePath: link }),
        isAuthorized: () => true,
      }),
      'failed',
    );
    assert.equal(await readFile(path, 'utf8'), 'code');
  }
});

test('validates text and rechecks authorization after native consent', async (context) => {
  const directory = await mkdtemp(join(tmpdir(), 'omuvo-test-save-code-'));
  context.after(() => rm(directory, { recursive: true, force: true }));
  const path = join(directory, 'snippet.txt');
  let approved = true;
  let picks = 0;
  const select = async () => {
    picks++;
    approved = false;
    return { canceled: false, filePath: path };
  };
  const isAuthorized = () => approved;
  assert.equal(
    await saveCodeToSelectedFile({ text: '测'.repeat(100_000), select, isAuthorized }),
    'failed',
  );
  assert.equal(picks, 0);
  assert.equal(
    await saveCodeToSelectedFile({ text: 'valid', select, isAuthorized }),
    'unavailable',
  );
  assert.equal(picks, 1);
  await assert.rejects(readFile(path), { code: 'ENOENT' });
  assert.equal(
    await saveCodeToSelectedFile({ text: 'still valid', select, isAuthorized }),
    'unavailable',
  );
  assert.equal(picks, 1);
});
