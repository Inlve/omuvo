import assert from 'node:assert/strict';
import { once } from 'node:events';
import { writeFile } from 'node:fs/promises';
import { isAbsolute, join } from 'node:path';
import { app, nativeTheme } from 'electron';

const profile = process.env.OMUVO_DESKTOP_PROFILE;
if (!profile) throw new Error('omuvo desktop smoke test requires an isolated profile');

app.commandLine.appendSwitch('use-mock-keychain');
app.setPath('appData', profile);

/** @param {import('electron').BrowserWindow} target */
async function waitForMount(target) {
  await target.webContents.executeJavaScript(`new Promise((resolve, reject) => {
    const deadline = performance.now() + 10000;
    const check = () => {
      const status = document.querySelector('[data-runtime-state]')?.getAttribute('data-runtime-state');
      if (status === 'connected') resolve();
      else if (performance.now() > deadline) reject(new Error('Workbench Runtime did not become available'));
      else setTimeout(check, 40);
    };
    check();
  })`);
}

/** @param {import('electron').BrowserWindow} initial */
async function verifyWorkbench(initial) {
  assert.equal(initial.getBackgroundColor().toLowerCase(), '#09090b');
  assert.equal(nativeTheme.themeSource, 'dark');
  const first = await initial.webContents.capturePage();
  assert.ok(!first.isEmpty(), 'First visible frame is empty');
  const pixels = first.toBitmap();
  let darkPixels = 0;
  for (let offset = 0; offset < pixels.length; offset += 4) {
    if (Math.max(pixels[offset], pixels[offset + 1], pixels[offset + 2]) < 100) darkPixels++;
  }
  assert.ok(darkPixels > pixels.length / 8, 'First visible frame is not predominantly dark');
  const theme = await initial.webContents.executeJavaScript(
    'document.documentElement.dataset.theme',
  );
  assert.equal(theme, 'dark');
  console.log('First visible Electron frame and native theme are dark.');
  await waitForMount(initial);
  let captureTarget = initial;
  if (process.platform === 'darwin') {
    const closed = once(initial, 'closed');
    initial.close();
    await closed;
    const created = once(app, 'browser-window-created');
    app.emit('activate');
    const [, reopened] = await created;
    if (!reopened) throw new Error('Could not reopen the closed workbench');
    if (!reopened.isVisible()) await once(reopened, 'show');
    captureTarget = reopened;
    await waitForMount(captureTarget);
  }
  const image = await captureTarget.webContents.capturePage();
  if (image.isEmpty()) throw new Error('Workbench capture was empty');
  const output = process.env.OMUVO_DESKTOP_SCREENSHOT_PATH ?? join(profile, 'workbench.png');
  if (!isAbsolute(output)) throw new Error('Screenshot output must be an absolute path');
  await writeFile(output, image.toPNG(), { flag: 'wx' });
  console.log('Workbench mounted and rendered a screenshot.');
}

app.once('browser-window-created', (_event, window) => {
  window.once('show', () => {
    void verifyWorkbench(window)
      .then(() => app.quit())
      .catch((error) => {
        console.error(error instanceof Error ? error.message : 'Desktop smoke verification failed');
        app.exit(1);
      });
  });
});

await import('../../apps/desktop/dist/main.js');
