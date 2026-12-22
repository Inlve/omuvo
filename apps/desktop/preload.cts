import type { DesktopPlatformBridge, PlatformActionResult } from '@omuvo/platform';
import electron = require('electron');

const { contextBridge, ipcRenderer } = electron;

const bridge: DesktopPlatformBridge = {
  async saveCode(text): Promise<PlatformActionResult> {
    if (window !== window.top || !navigator.userActivation?.isActive) return 'unavailable';
    const maxCodeBytes = 256 * 1024;
    if (typeof text !== 'string' || !text.length || text.length > maxCodeBytes) return 'failed';
    if (new TextEncoder().encode(text).byteLength > maxCodeBytes) return 'failed';
    const result: unknown = await ipcRenderer.invoke('omuvo:local-files:save-code', text);
    switch (result) {
      case 'succeeded':
      case 'cancelled':
      case 'unavailable':
      case 'failed':
        return result;
      default:
        return 'failed';
    }
  },
};

if (window === window.top) contextBridge.exposeInMainWorld('omuvoPlatform', bridge);
