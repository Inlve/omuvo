export type CodeBlockActionId = 'clipboard.writeText' | 'localFiles.saveCode';
export type CodeBlockAction = Readonly<{ id: CodeBlockActionId; status: 'available' }>;
export type PlatformActionResult = 'succeeded' | 'cancelled' | 'unavailable' | 'failed';

export interface PlatformActions {
  subscribe(listener: () => void): () => void;
  getSnapshot(): readonly CodeBlockAction[];
  run(id: CodeBlockActionId, text: string): Promise<PlatformActionResult>;
}

export interface DesktopPlatformBridge {
  writeClipboardText(text: string): Promise<PlatformActionResult>;
  saveCode(text: string): Promise<PlatformActionResult>;
}

interface ActionEnvironment {
  getClipboard(): Pick<Clipboard, 'writeText'> | undefined;
  getDesktopBridge(): DesktopPlatformBridge | undefined;
  subscribe(listener: () => void): () => void;
}

interface ActionProvider {
  capability: CodeBlockAction;
  resolve(): ((text: string) => Promise<PlatformActionResult>) | undefined;
}

function browserEnvironment(): ActionEnvironment {
  const host = window as Window & { omuvoPlatform?: DesktopPlatformBridge };
  return {
    getClipboard: () => host.navigator.clipboard,
    getDesktopBridge: () => host.omuvoPlatform,
    subscribe(listener) {
      host.addEventListener('focus', listener);
      host.addEventListener('pageshow', listener);
      return () => {
        host.removeEventListener('focus', listener);
        host.removeEventListener('pageshow', listener);
      };
    },
  };
}

export function createPlatformActions(environment = browserEnvironment()): PlatformActions {
  const providers = [
    {
      capability: { id: 'clipboard.writeText', status: 'available' },
      resolve() {
        const bridge = environment.getDesktopBridge();
        if (typeof bridge?.writeClipboardText === 'function')
          return (text: string) => bridge.writeClipboardText(text);
        const clipboard = environment.getClipboard();
        if (typeof clipboard?.writeText !== 'function') return;
        return async (text: string) => {
          await clipboard.writeText(text);
          return 'succeeded';
        };
      },
    },
    {
      capability: { id: 'localFiles.saveCode', status: 'available' },
      resolve() {
        const bridge = environment.getDesktopBridge();
        if (typeof bridge?.saveCode !== 'function') return;
        return (text: string) => bridge.saveCode(text);
      },
    },
  ] as const satisfies readonly ActionProvider[];
  const available = () =>
    Object.freeze(
      providers.filter((provider) => provider.resolve()).map(({ capability }) => capability),
    );
  const listeners = new Set<() => void>();
  let snapshot: readonly CodeBlockAction[] = available();
  let stopWatching: (() => void) | undefined;

  function refresh() {
    const next = available();
    if (
      snapshot.length === next.length &&
      snapshot.every((action, index) => action === next[index])
    )
      return;
    snapshot = next;
    for (const listener of listeners) listener();
  }

  return {
    subscribe(listener) {
      listeners.add(listener);
      stopWatching ??= environment.subscribe(refresh);
      refresh();
      return () => {
        listeners.delete(listener);
        if (listeners.size === 0) {
          stopWatching?.();
          stopWatching = undefined;
        }
      };
    },
    getSnapshot: () => snapshot,
    async run(id, text) {
      try {
        const perform = providers.find(({ capability }) => capability.id === id)?.resolve();
        if (!perform) {
          refresh();
          return 'unavailable';
        }
        return await perform(text);
      } catch {
        return 'failed';
      }
    },
  };
}
