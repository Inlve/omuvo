import type { Earlier, TimelineItem } from '@omuvo/protocol/v1';

export const MAX_READING_PAGES = 4;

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

export type HistoryWindow = {
  items: TimelineItem[];
  earlier: Earlier;
  pages: number;
  exhausted?: boolean;
};

export function extendHistory(
  window: HistoryWindow,
  page: { items: TimelineItem[]; earlier: Earlier },
) {
  const items = prependHistory(window.items, page.items);
  return {
    items,
    earlier: page.earlier,
    pages: window.pages + 1,
    exhausted: items.length === window.items.length,
  };
}
