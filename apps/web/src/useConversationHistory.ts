import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { RuntimeClient } from '@omuvo/client';
import type { Earlier, TimelineItem } from '@omuvo/protocol/v1';
import {
  extendHistory,
  MAX_READING_PAGES,
  prependHistory,
  type HistoryWindow,
} from './conversationReading';

type ReadingState = HistoryWindow & {
  root: { sessionId: string | null; first?: string; available: boolean };
  loading?: boolean;
  failed?: boolean;
};

const empty = { items: [], pages: 0 };

export function useConversationHistory(
  client: RuntimeClient,
  sessionId: string | null,
  live: TimelineItem[],
  earlier: Earlier,
  available: boolean,
) {
  const first = live[0]?.itemId;
  const root = useMemo(() => ({ sessionId, first, available }), [sessionId, first, available]);
  const generation = useRef<object | null>(null);
  const pending = useRef<object | null>(null);
  const [state, setState] = useState<ReadingState>();
  const current: ReadingState = state?.root === root ? state : { ...empty, root, earlier };
  const shifted = Boolean(
    state?.root.sessionId === sessionId && state.root.first !== first && state.pages > 0,
  );
  const boundary = current.items[0]?.itemId ?? first;
  const atLimit = current.pages >= MAX_READING_PAGES && current.earlier !== 'none';
  const mayLoad = Boolean(
    available &&
    sessionId &&
    boundary &&
    current.earlier !== 'none' &&
    !current.exhausted &&
    !atLimit,
  );

  useLayoutEffect(() => {
    generation.current = root;
    return () => {
      generation.current = null;
    };
  }, [root]);

  const items = useMemo(
    () => (current.items.length ? prependHistory(live, current.items) : live),
    [current.items, live],
  );

  async function loadEarlier() {
    if (!sessionId || !boundary || !mayLoad || pending.current === root) return;
    pending.current = root;
    const loading = { ...current, failed: false, loading: true };
    setState(loading);
    try {
      const result = await client.history(sessionId, boundary);
      if (generation.current === root) {
        const liveIds = new Set(live.map(({ itemId }) => itemId));
        const page = {
          ...result.timeline,
          items: result.timeline.items.filter(({ itemId }) => !liveIds.has(itemId)),
        };
        setState({ root, ...extendHistory(current, page) });
      }
    } catch {
      if (generation.current === root) setState({ ...current, failed: true, loading: false });
    } finally {
      if (pending.current === root) pending.current = null;
    }
  }

  return {
    items,
    status: {
      earlier: current.earlier,
      atLimit,
      mayLoad,
      loading: current.loading,
      failed: current.failed,
      shifted,
      loadEarlier,
    },
  };
}
