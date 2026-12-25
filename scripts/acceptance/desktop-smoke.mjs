import { once } from 'node:events';
import { writeFile } from 'node:fs/promises';
import { isAbsolute, join } from 'node:path';
import { app } from 'electron';

const profile = process.env.OMUVO_DESKTOP_PROFILE;
if (!profile) throw new Error('omuvo desktop smoke test requires an isolated profile');

app.commandLine.appendSwitch('use-mock-keychain');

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
