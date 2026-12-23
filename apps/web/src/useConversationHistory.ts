import { useMemo, useRef, useState } from 'react';
import type { RuntimeClient } from '@omuvo/client';
import type { Earlier, TimelineItem } from '@omuvo/protocol/v1';
import {
  emptyReading,
  extendHistory,
  MAX_READING_PAGES,
  prependHistory,
  reconcileReading,
  type HistoryAccess,
} from './conversationReading';

export function useConversationHistory(
  client: RuntimeClient,
  sessionId: string | null,
  live: TimelineItem[],
  earlier: Earlier,
  access: HistoryAccess,
) {
  const pending = useRef<object | null>(null);
  const input = { sessionId, live, earlier, access };
  const [state, setState] = useState(() => emptyReading(input));
  const current = reconcileReading(state, input);
  if (current !== state) setState(current);
  const { window, requestKey } = current;
  const boundary = window.items[0]?.itemId ?? live[0]?.itemId;
  const atLimit =
    window.earlier !== 'none' && (window.pages >= MAX_READING_PAGES || window.atCapacity === true);
  const mayLoad = Boolean(
    access === 'available' &&
    sessionId &&
    boundary &&
    window.earlier !== 'none' &&
    !window.exhausted &&
    !atLimit,
  );

  const items = useMemo(
    () => (window.items.length ? prependHistory(live, window.items) : live),
    [window.items, live],
  );

  async function loadEarlier() {
    if (!sessionId || !boundary || !mayLoad || pending.current === requestKey) return;
    pending.current = requestKey;
    setState((latest) =>
      latest.requestKey === requestKey ? { ...latest, failed: false, loading: true } : latest,
    );
    try {
      const result = await client.history(sessionId, boundary);
      setState((latest) => {
        if (latest.requestKey !== requestKey) return latest;
        const liveIds = new Set(latest.live.map(({ itemId }) => itemId));
        const page = {
          ...result.timeline,
          items: result.timeline.items.filter(({ itemId }) => !liveIds.has(itemId)),
        };
        return {
          ...latest,
          window: extendHistory(latest.window, page),
          loading: false,
          shifted: false,
        };
      });
    } catch {
      setState((latest) =>
        latest.requestKey === requestKey ? { ...latest, failed: true, loading: false } : latest,
      );
    } finally {
      if (pending.current === requestKey) pending.current = null;
    }
  }

  return {
    items,
    status: {
      earlier: window.earlier,
      atLimit,
      mayLoad,
      loading: current.loading,
      failed: current.failed,
      shifted: current.shifted,
      loadEarlier,
    },
  };
}
