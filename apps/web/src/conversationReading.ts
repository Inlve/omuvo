import {
  MAX_HISTORY_PAGE_BYTES,
  MAX_HISTORY_PAGE_ITEMS,
  type Earlier,
  type TimelineItem,
  type Turn,
} from '@omuvo/protocol/v1';

export const MAX_READING_PAGES = 4;
const encoder = new TextEncoder();

export function prependHistory(previous: TimelineItem[], older: TimelineItem[]) {
  const newer = new Set(previous.map(({ itemId }) => itemId));
  return [...older.filter(({ itemId }) => !newer.has(itemId)), ...previous];
}

export function findTimelineItems(items: TimelineItem[], search: string) {
  const query = search.trim().toLowerCase();
  if (!query) return [];

  return items.filter((item) => {
    const fields = [
      'text' in item ? item.text : undefined,
      'title' in item ? item.title : undefined,
      'label' in item ? item.label : undefined,
      'pathLabel' in item ? item.pathLabel : undefined,
      ...(item.kind === 'plan' ? (item.steps ?? []).map(({ text }) => text) : []),
    ];
    return fields.some((field) => field?.toLowerCase().includes(query));
  });
}

export function quoteMessage(draft: string, message: string) {
  const quote = message
    .split('\n')
    .map((line) => '> ' + line)
    .join('\n');
  return draft + (draft ? '\n\n' : '') + quote + '\n\n';
}

export function finishedWithoutReply(
  turn: Turn | undefined,
  items: TimelineItem[],
  requestCount: number,
) {
  if (turn?.status !== 'completed' || requestCount > 0) return false;
  const current = items.filter(({ turnId }) => turnId === turn.turnId);
  return current.length > 0 && current.every(({ kind }) => kind === 'user');
}

export type HistoryWindow = {
  items: TimelineItem[];
  earlier: Earlier;
  pages: number;
  exhausted?: boolean;
  atCapacity?: boolean;
};

type ReadingInput = {
  sessionId: string | null;
  live: TimelineItem[];
  earlier: Earlier;
  access: 'available' | 'paused' | 'unavailable';
};

export type HistoryAccess = ReadingInput['access'];

export type ReadingState = ReadingInput & {
  window: HistoryWindow;
  requestKey: object;
  shifted?: boolean;
  loading?: boolean;
  failed?: boolean;
};

export function emptyReading(input: ReadingInput): ReadingState {
  return { ...input, window: { items: [], earlier: input.earlier, pages: 0 }, requestKey: {} };
}

function boundedHistory(window: HistoryWindow): HistoryWindow {
  let bytes = 2;
  const oldest = Math.max(0, window.items.length - MAX_READING_PAGES * MAX_HISTORY_PAGE_ITEMS);
  let retainFrom = window.items.length;
  while (retainFrom > oldest) {
    const item = window.items[retainFrom - 1];
    const itemBytes = encoder.encode(JSON.stringify(item)).byteLength;
    const separator = retainFrom < window.items.length ? 1 : 0;
    if (
      itemBytes + 2 > MAX_HISTORY_PAGE_BYTES ||
      bytes + itemBytes + separator > MAX_READING_PAGES * MAX_HISTORY_PAGE_BYTES
    )
      break;
    bytes += itemBytes + separator;
    retainFrom--;
  }
  return retainFrom === 0
    ? window
    : {
        ...window,
        items: window.items.slice(retainFrom),
        earlier: 'omitted',
        atCapacity: true,
      };
}

function liveAdvance(state: ReadingState, input: ReadingInput): number | undefined {
  if (state.live === input.live && state.earlier === input.earlier) return 0;
  const overlap = state.live.findIndex(({ itemId }) => itemId === input.live[0]?.itemId);
  if (overlap < 0 || (overlap > 0 ? input.earlier !== 'omitted' : state.earlier !== input.earlier))
    return;
  const shared = state.live.slice(overlap);
  if (
    !shared.every(({ itemId }, index) => itemId === input.live[index]?.itemId) ||
    !shared.some((item, index) => item === input.live[index])
  )
    return;
  const trimmed = state.live.slice(0, overlap);
  if (trimmed.some(({ status }) => status === 'streaming')) return;
  const previousIds = new Set([
    ...state.window.items.map(({ itemId }) => itemId),
    ...trimmed.map(({ itemId }) => itemId),
  ]);
  if (input.live.slice(shared.length).some(({ itemId }) => previousIds.has(itemId))) return;
  return overlap;
}

export function reconcileReading(state: ReadingState, input: ReadingInput): ReadingState {
  if (
    state.sessionId === input.sessionId &&
    state.live === input.live &&
    state.earlier === input.earlier &&
    state.access === input.access
  )
    return state;
  if (
    state.sessionId !== input.sessionId ||
    state.access === 'unavailable' ||
    input.access === 'unavailable'
  )
    return emptyReading(input);
  const advance = liveAdvance(state, input);
  if (advance === undefined)
    return { ...emptyReading(input), shifted: state.window.items.length > 0 };
  const window = advance
    ? boundedHistory({
        ...state.window,
        items: [...state.window.items, ...state.live.slice(0, advance)],
      })
    : state.window;
  return advance || input.access !== state.access
    ? { ...state, ...input, window, requestKey: {}, loading: false, failed: false }
    : { ...state, ...input };
}

export function extendHistory(
  window: HistoryWindow,
  page: { items: TimelineItem[]; earlier: Earlier },
) {
  const items = prependHistory(window.items, page.items);
  return boundedHistory({
    items,
    earlier: page.earlier,
    pages: window.pages + 1,
    exhausted: items.length === window.items.length,
  });
}
