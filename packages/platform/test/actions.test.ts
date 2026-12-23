import assert from 'node:assert/strict';
import test from 'node:test';
import { createPlatformActions, type DesktopPlatformBridge } from '../index.ts';

test('renders common and enhanced actions according to the registered services', async () => {
  let change: (() => void) | undefined;
  let bridge: DesktopPlatformBridge | undefined;
  const copied: string[] = [];
  const nativeCopies: string[] = [];
  const saved: string[] = [];
  const actions = createPlatformActions({
    getClipboard: () => ({
      async writeText(text) {
        copied.push(text);
      },
    }),
    getDesktopBridge: () => bridge,
    subscribe(listener) {
      change = listener;
      return () => {
        change = undefined;
      };
    },
  });
  const ids = () => actions.getSnapshot().map(({ id }) => id);
  let updates = 0;
  const unsubscribe = actions.subscribe(() => updates++);
  const initial = actions.getSnapshot();
  assert.deepEqual(ids(), ['clipboard.writeText']);
  assert.equal(await actions.run('clipboard.writeText', 'code'), 'succeeded');
  assert.equal(await actions.run('localFiles.saveCode', 'code'), 'unavailable');
  assert.equal(actions.getSnapshot(), initial);
  assert.equal(updates, 0);
  assert.deepEqual(copied, ['code']);

  bridge = {
    async writeClipboardText(text) {
      nativeCopies.push(text);
      return text === 'denied' ? 'unavailable' : 'succeeded';
    },
    async saveCode(text) {
      saved.push(text);
      return 'cancelled';
    },
  };
  change?.();
  assert.deepEqual(ids(), ['clipboard.writeText', 'localFiles.saveCode']);
  assert.equal(await actions.run('clipboard.writeText', 'code block'), 'succeeded');
  assert.equal(await actions.run('clipboard.writeText', 'denied'), 'unavailable');
  assert.deepEqual(nativeCopies, ['code block', 'denied']);
  assert.deepEqual(copied, ['code']);
  assert.deepEqual(saved, []);
  assert.equal(await actions.run('localFiles.saveCode', 'selected text'), 'cancelled');
  assert.deepEqual(saved, ['selected text']);

  bridge = undefined;
  assert.equal(await actions.run('localFiles.saveCode', 'new text'), 'unavailable');
  assert.deepEqual(ids(), ['clipboard.writeText']);
  assert.equal(updates, 2);
  assert.deepEqual(saved, ['selected text']);
  unsubscribe();
  assert.equal(change, undefined);
});

test('offers desktop text copy even when the browser has no clipboard access', async () => {
  const written: string[] = [];
  const actions = createPlatformActions({
    getClipboard: () => undefined,
    getDesktopBridge: () => ({
      async writeClipboardText(text) {
        written.push(text);
        return 'succeeded';
      },
      async saveCode() {
        return 'cancelled';
      },
    }),
    subscribe: () => () => {},
  });
  assert.ok(actions.getSnapshot().some(({ id }) => id === 'clipboard.writeText'));
  assert.equal(await actions.run('clipboard.writeText', 'Message body'), 'succeeded');
  assert.deepEqual(written, ['Message body']);
});

test('surfaces provider failures without falling back to another operation', async () => {
  const actions = createPlatformActions({
    getClipboard: () => ({
      async writeText() {
        throw new Error('Denied');
      },
    }),
    getDesktopBridge: () => undefined,
    subscribe: () => () => {},
  });
  assert.equal(await actions.run('clipboard.writeText', 'private text'), 'failed');
  assert.equal(await actions.run('localFiles.saveCode', 'private text'), 'unavailable');
});
