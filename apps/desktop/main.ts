import { fileURLToPath } from 'node:url';
import { app, BrowserWindow, clipboard, dialog, ipcMain, session } from 'electron';
import type { IpcMainInvokeEvent, Session } from 'electron';
import type { PlatformActionResult } from '@omuvo/platform';
import { saveCodeToSelectedFile } from './save-code.js';

const saveCodeChannel = 'omuvo:local-files:save-code';
const copyTextChannel = 'omuvo:clipboard:write-text';
const maxClipboardBytes = 256 * 1024;

const configuredUrl = process.env.OMUVO_URL;
delete process.env.OMUVO_URL;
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

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') app.quit();
});

void app
  .whenReady()
  .then(startWorkbench)
  .catch(() => {
    console.error('omuvo desktop: cannot open the workbench');
    app.exit(1);
  });

function configureSession() {
  const workbenchSession = session.fromPartition('workbench');
  workbenchSession.setPermissionCheckHandler(() => false);
  workbenchSession.setPermissionRequestHandler((_contents, _permission, reply) => reply(false));
  workbenchSession.on('will-download', (event) => event.preventDefault());
  workbenchSession.webRequest.onBeforeRequest((request, reply) => {
    const requested = new URL(request.url);
    const localHttp = requested.protocol === 'http:' && requested.origin === endpoint.origin;
    const localWebSocket =
      requested.protocol === 'ws:' &&
      requested.host === endpoint.host &&
      requested.pathname === '/v1' &&
      !requested.search &&
      !requested.hash;
    reply({
      cancel: Boolean(requested.username || requested.password) || (!localHttp && !localWebSocket),
    });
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
      preload: fileURLToPath(new URL('./preload.cjs', import.meta.url)),
    },
  });
  window.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
  window.webContents.on('will-navigate', (event, destination) => {
    const requested = new URL(event.url ?? destination);
    if (requested.protocol !== 'http:' || requested.origin !== endpoint.origin)
      event.preventDefault();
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
  registerPlatformActions(workbenchSession);
  await showWorkbench(endpoint.href, workbenchSession);
  const reopenWorkbench = async () => {
    if (BrowserWindow.getAllWindows().length) return;
    return showWorkbench(endpoint.origin, workbenchSession);
  };
  app.on('activate', () => {
    void reopenWorkbench().catch(() => {
      console.error('omuvo desktop: cannot reopen the workbench');
      app.exit(1);
    });
  });
}

function workbenchWindow(event: IpcMainInvokeEvent, workbenchSession: Session) {
  const contents = event.sender;
  if (contents.isDestroyed() || contents.session !== workbenchSession) return;
  const frame = event.senderFrame;
  if (!frame || frame.detached || frame !== contents.mainFrame) return;
  const url = URL.parse(frame.url);
  if (url?.origin !== endpoint.origin || url.pathname !== '/') return;
  return BrowserWindow.fromWebContents(contents) ?? undefined;
}

function registerPlatformActions(workbenchSession: Session) {
  ipcMain.handle(copyTextChannel, (event, text: unknown): PlatformActionResult => {
    if (!workbenchWindow(event, workbenchSession)) return 'unavailable';
    if (typeof text !== 'string' || !text.length || text.length > maxClipboardBytes)
      return 'failed';
    if (Buffer.byteLength(text) > maxClipboardBytes) return 'failed';
    clipboard.writeText(text);
    return 'succeeded';
  });

  let saving = false;
  ipcMain.handle(saveCodeChannel, async (event, text: unknown): Promise<PlatformActionResult> => {
    const contents = event.sender;
    const window = workbenchWindow(event, workbenchSession);
    if (!window || saving) return 'unavailable';
    saving = true;
    let navigated = false;
    function onNavigation(details: { isMainFrame: boolean; isSameDocument: boolean }) {
      if (details.isMainFrame && !details.isSameDocument) navigated = true;
    }
    contents.on('did-start-navigation', onNavigation);
    try {
      return await saveCodeToSelectedFile({
        text,
        select: () => dialog.showSaveDialog(window, { defaultPath: 'snippet.txt' }),
        isAuthorized: () => !navigated && workbenchWindow(event, workbenchSession) === window,
      });
    } finally {
      contents.off('did-start-navigation', onNavigation);
      saving = false;
    }
  });
}
