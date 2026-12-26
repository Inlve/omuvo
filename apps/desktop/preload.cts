import type { DesktopPlatformBridge, PlatformActionResult } from '@omuvo/platform';
import electron = require('electron');

const { contextBridge, ipcRenderer } = electron;

async function invokeText(
  channel: 'omuvo:clipboard:write-text' | 'omuvo:local-files:save-code',
  text: string,
): Promise<PlatformActionResult> {
  if (window !== window.top || !navigator.userActivation?.isActive) return 'unavailable';
  const maxTextBytes = 256 * 1024;
  if (typeof text !== 'string' || !text.length || text.length > maxTextBytes) return 'failed';
  if (new TextEncoder().encode(text).byteLength > maxTextBytes) return 'failed';
  const result: unknown = await ipcRenderer.invoke(channel, text);
  switch (result) {
    case 'succeeded':
    case 'cancelled':
    case 'unavailable':
    case 'failed':
      return result;
    default:
      return 'failed';
  }
}

const bridge: DesktopPlatformBridge = {
  writeClipboardText: (text) => invokeText('omuvo:clipboard:write-text', text),
  saveCode: (text) => invokeText('omuvo:local-files:save-code', text),
};

if (window === window.top) {
  contextBridge.exposeInMainWorld('omuvoPlatform', bridge);
  contextBridge.exposeInMainWorld('omuvoNativeTheme', {
    initial: process.argv.find((argument) => argument.startsWith('--omuvo-theme='))?.split('=')[1],
    set(value: unknown) {
      if (!navigator.userActivation?.isActive) return;
      if (value !== 'dark' && value !== 'light' && value !== 'system') return;
      void ipcRenderer.invoke('omuvo:theme:set', value);
    },
  });
}
