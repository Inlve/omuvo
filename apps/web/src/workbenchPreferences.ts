import { MAX_SAVED_OFFSET, MAX_SAVED_POSITIONS } from '@omuvo/protocol/v1';
import type {
  SavedLayout,
  SavedPosition,
  WorkbenchResult,
  WorkbenchState,
} from '@omuvo/protocol/v1';
import type { SendShortcut } from './composerDraft.ts';

export const defaultLayout = {
  sidebarWidth: 292,
  readingWidth: 776,
  sidebarPosition: 'left' as 'left' | 'right',
  showReviews: true,
  showLibrary: true,
  showQuota: true,
};

export const defaultSidebar = {
  order: 'recent' as 'recent' | 'title',
  showUnassigned: true,
  showDates: false,
};

export type Layout = typeof defaultLayout;
export type SidebarPreferences = typeof defaultSidebar;
export type Preferences = Omit<WorkbenchState, 'drafts'>;
export type ReadingPosition = { follow: boolean; itemId?: string; offset: number; latest?: string };
export type ReadingPositions = Map<string, ReadingPosition>;

export function adoptReadingPositions(
  cache: ReadingPositions,
  previous: SavedPosition[],
  next: SavedPosition[],
  activeSession: string | null,
  initial: boolean,
) {
  let initialActivePosition: { sessionId: string; position: ReadingPosition } | undefined;
  for (const { sessionId } of previous) {
    if (sessionId !== activeSession) cache.delete(sessionId);
  }
  for (const { sessionId, itemId, offset } of next) {
    if (sessionId !== activeSession || (initial && !cache.has(sessionId))) {
      const position = { follow: false, itemId, offset };
      cache.set(sessionId, position);
      if (sessionId === activeSession) initialActivePosition = { sessionId, position };
    }
  }
  return initialActivePosition;
}

export function rememberPosition(
  current: SavedPosition[],
  sessionId: string,
  itemId?: string,
  offset = 0,
) {
  const bounded = Math.max(-MAX_SAVED_OFFSET, Math.min(MAX_SAVED_OFFSET, Math.round(offset)));
  const existing = current.find((position) => position.sessionId === sessionId);
  if (existing?.itemId === itemId && (existing === undefined || existing.offset === bounded))
    return current;
  const remaining = current.filter((position) => position.sessionId !== sessionId);
  return itemId
    ? [...remaining.slice(1 - MAX_SAVED_POSITIONS), { sessionId, itemId, offset: bounded }]
    : remaining;
}

export function reconcileSave(observed: WorkbenchResult, attempted: WorkbenchResult) {
  if (savedStateKey(observed.state) === savedStateKey(attempted.state)) return 'observed';
  return observed.revision === attempted.revision ? 'unchanged' : 'conflict';
}

export function restoreLayout({
  sidebarWidth,
  readingWidth,
  sidebarPosition,
  showReviews,
  showLibrary,
  showQuota,
}: SavedLayout): Layout {
  return {
    sidebarWidth,
    readingWidth,
    sidebarPosition: sidebarPosition === 'right' ? 'right' : 'left',
    showReviews,
    showLibrary,
    showQuota,
  };
}

export function restoreSidebar({
  order,
  showUnassigned,
  showDates,
}: SavedLayout): SidebarPreferences {
  return { order: order === 'title' ? 'title' : 'recent', showUnassigned, showDates };
}

export function restoreShortcut({ sendShortcut }: SavedLayout): SendShortcut {
  return sendShortcut === 'modifier-enter' ? 'modifier-enter' : 'enter';
}

export function withSavedDrafts(
  preferences: Preferences,
  drafts: WorkbenchState['drafts'],
): WorkbenchState {
  return { ...preferences, ...(drafts ? { drafts } : {}) };
}

export function savedStateKey(state?: WorkbenchState) {
  return JSON.stringify(state, (_key, value: unknown) =>
    value && typeof value === 'object' && !Array.isArray(value)
      ? Object.fromEntries(
          Object.entries(value).sort(([first], [second]) =>
            first < second ? -1 : first > second ? 1 : 0,
          ),
        )
      : value,
  );
}
