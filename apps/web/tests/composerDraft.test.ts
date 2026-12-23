import assert from 'node:assert/strict';
import test from 'node:test';
import {
  appendAttachments,
  listDirectory,
  preparePrompt,
  readAttachments,
  validPrompt,
} from '../src/composerDraft.ts';

test('checks the combined UTF-8 prompt and keeps image bodies out of text', async () => {
  const files = await readAttachments(
    [new File(['context'], 'note.txt')],
    'files',
    (kind, name) => kind + ' ' + name,
  );
  const image = {
    id: 'image',
    kind: 'image',
    name: 'input.png',
    pngBase64: 'secret',
    scaled: false,
  } as const;
  const attachments = appendAttachments(files, [image])!;
  assert.equal(
    preparePrompt({ text: 'Review', attachments }, 'Local note'),
    'Review\n\nfile note.txt\ncontext\n\nLocal note',
  );
  assert.equal(validPrompt('界'.repeat(2730) + 'ab'), true);
  assert.equal(validPrompt('界'.repeat(2730) + 'abc'), false);
  assert.equal(validPrompt('  \n '), false);
  assert.equal(appendAttachments(attachments, [image]), undefined);
  assert.equal(appendAttachments([...files, ...files, ...files, ...files], files), undefined);
});

test('selects bounded relative file names and skips hidden or invalid entries', () => {
  assert.deepEqual(
    listDirectory([
      { webkitRelativePath: 'root/docs/test.md' },
      { webkitRelativePath: 'root/.git/config' },
      { webkitRelativePath: 'root/results/.private' },
      { webkitRelativePath: 'root/../other' },
      { webkitRelativePath: 'unscoped.txt' },
    ]),
    ['docs/test.md'],
  );
  assert.equal(
    listDirectory(
      Array.from({ length: 41 }, (_, index) => ({ webkitRelativePath: `root/${index}.txt` })),
    ).length,
    40,
  );
});

test('rejects oversized or binary text and images on an unsupported profile', async () => {
  await assert.rejects(
    readAttachments([new File(['a'.repeat(4097)], 'large.txt')], 'files', () => ''),
  );
  await assert.rejects(
    readAttachments([new File([new Uint8Array([255])], 'invalid.txt')], 'files', () => ''),
  );
  await assert.rejects(
    readAttachments([new File([''], 'image.png', { type: 'image/png' })], 'files', () => ''),
  );
});
