import { writeFile } from 'node:fs/promises';
import { once } from 'node:events';
import { isAbsolute, join } from 'node:path';
import { app, BrowserWindow, session } from 'electron';
import type { Session } from 'electron';

const configuredUrl = process.env.OMUVO_URL;
if (!configuredUrl) throw new Error('omuvo Desktop requires an explicit loopback HTTP endpoint');
const endpoint = new URL(configuredUrl);
if (
  endpoint.protocol !== 'http:' ||
  endpoint.hostname !== '127.0.0.1' ||
  !endpoint.port ||
  endpoint.username ||
  endpoint.password
) {
  throw new Error('omuvo Desktop requires an explicit loopback HTTP endpoint');
}

const configuredProfile = process.env.OMUVO_DESKTOP_PROFILE;
if (!configuredProfile) throw new Error('omuvo Desktop requires an isolated profile');
const profile: string = configuredProfile;
app.setPath('userData', profile);
app.setPath('sessionData', profile);
for (const option of [
  'disable-background-networking',
  'disable-component-update',
  'disable-notifications',
  'disable-sync',
]) {
  app.commandLine.appendSwitch(option);
}
app.commandLine.appendSwitch(
  'disable-features',
  'DialMediaRouteProvider,MediaRouter,NativeNotifications,SystemNotifications,NewMacNotificationAPI',
);
if (process.env.OMUVO_DESKTOP_SMOKE === '1') {
  app.commandLine.appendSwitch('use-mock-keychain');
}

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') app.quit();
});

void app
  .whenReady()
  .then(startWorkbench)
  .catch((error) => {
    console.error('omuvo desktop:', error instanceof Error ? error.message : String(error));
    app.exit(1);
  });

function configureSession() {
  const workbenchSession = session.fromPartition('workbench');
  workbenchSession.setPermissionCheckHandler(() => false);
  workbenchSession.setPermissionRequestHandler((_contents, _permission, reply) => reply(false));
  workbenchSession.on('will-download', (event) => event.preventDefault());
  workbenchSession.webRequest.onBeforeRequest((request, reply) => {
    const requested = new URL(request.url);
    reply({ cancel: requested.origin !== endpoint.origin });
  });
  return workbenchSession;
}

async function showWorkbench(url: string, workbenchSession: Session) {
  const window = new BrowserWindow({
    title: 'omuvo',
    width: 1390,
    height: 900,
    minWidth: 900,
    minHeight: 620,
    show: false,
    backgroundColor: '#f7f7fa',
    webPreferences: {
      session: workbenchSession,
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
    },
  });
  window.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
  window.webContents.on('will-navigate', (event, destination) => {
    if (new URL(event.url ?? destination).origin !== endpoint.origin) event.preventDefault();
  });
  window.webContents.on('render-process-gone', (_event, details) => {
    console.error('omuvo renderer exited:', details.reason);
    app.exit(1);
  });
  await window.loadURL(url);
  window.show();
  return window;
}

async function startWorkbench() {
  const workbenchSession = configureSession();
  const window = await showWorkbench(endpoint.href, workbenchSession);
  const reopenWorkbench = async () => {
    if (BrowserWindow.getAllWindows().length) return;
    return showWorkbench(endpoint.origin, workbenchSession);
  };
  app.on('activate', () => {
    void reopenWorkbench().catch((error) => {
      console.error(error instanceof Error ? error.message : String(error));
      app.exit(1);
    });
  });
  if (process.env.OMUVO_DESKTOP_SMOKE === '1') {
    await verifyWorkbench(window, reopenWorkbench);
    app.quit();
  }
}

async function verifyWorkbench(
  window: BrowserWindow,
  reopenWorkbench: () => Promise<BrowserWindow | undefined>,
) {
  const waitForMount = (target: BrowserWindow): Promise<unknown> =>
    target.webContents.executeJavaScript(`new Promise((resolve, reject) => {
    const deadline = performance.now() + 10000;
    const check = () => {
      const status = document.querySelector('[data-runtime-state]')?.getAttribute('data-runtime-state');
      if (status === 'connected') resolve();
      else if (status === 'unavailable') reject(new Error('Workbench Runtime is unavailable'));
      else if (performance.now() > deadline) reject(new Error('React mount timed out'));
      else setTimeout(check, 40);
    };
    check();
  })`);
  await waitForMount(window);
  let captureTarget = window;
  if (process.platform === 'darwin') {
    const closed = once(window, 'closed');
    window.close();
    await closed;
    const reopened = await reopenWorkbench();
    if (!reopened) throw new Error('Could not reopen the closed workbench');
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
