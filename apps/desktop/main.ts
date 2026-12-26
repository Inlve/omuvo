import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { app, BrowserWindow, clipboard, dialog, ipcMain, nativeTheme, session } from 'electron';
import type { IpcMainInvokeEvent, Session } from 'electron';
import type { PlatformActionResult } from '@omuvo/platform';
import { saveCodeToSelectedFile } from './save-code.js';
import { isAllowedNavigation, isAllowedRequest, validateDesktopProfile } from './security.js';
import startupTheme from './startup-theme.json' with { type: 'json' };
import { isTheme, readTheme, saveTheme } from './theme.js';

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
const profile: string = validateDesktopProfile(configuredProfile);
const appearanceDirectory = join(app.getPath('appData'), 'omuvo');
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
    reply({ cancel: !isAllowedRequest(request.url, endpoint) });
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
    backgroundColor: startupTheme.backgroundColor,
    webPreferences: {
      additionalArguments: ['--omuvo-theme=' + nativeTheme.themeSource],
      session: workbenchSession,
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
      preload: fileURLToPath(new URL('./preload.cjs', import.meta.url)),
    },
  });
  window.webContents.setWindowOpenHandler(() => ({ action: 'deny' }));
  window.webContents.on('will-navigate', (event, destination) => {
    if (!isAllowedNavigation(event.url ?? destination, endpoint)) event.preventDefault();
  });
  window.webContents.on('render-process-gone', (_event, details) => {
    console.error('omuvo renderer exited:', details.reason);
    app.exit(1);
  });
  await Promise.all([
    new Promise<void>((resolve) => window.once('ready-to-show', () => resolve())),
    window.loadURL(url),
  ]);
  window.show();
  return window;
}

async function startWorkbench() {
  nativeTheme.themeSource = readTheme(appearanceDirectory);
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
  ipcMain.handle('omuvo:theme:set', (event, value: unknown) => {
    if (!workbenchWindow(event, workbenchSession) || !isTheme(value)) return;
    nativeTheme.themeSource = value;
    try {
      saveTheme(appearanceDirectory, value);
    } catch {
      console.warn('omuvo desktop: theme preference not saved');
    }
  });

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
