import { useCallback, useEffect, useRef, useState } from 'react';
import type { RuntimeClient, SessionActivity, SubscriptionState } from '@omuvo/client';
import type { SessionSnapshot, SessionSummary } from '@omuvo/protocol/v1';
import { SessionActivityTracker, type ActivityBadge } from './activity';

type PutSession = (session: SessionSummary) => void;
export function useRuntime(client: RuntimeClient) {
  const [connection, setConnection] = useState(client.state);
  useEffect(() => {
    const unwatch = client.watchState(setConnection);
    const connect = () => client.connect();
    const onVisible = () => {
      if (
        document.visibilityState === 'visible' &&
        client.state.status === 'disconnected' &&
        !['unauthenticated', 'forbidden', 'incompatible_version'].includes(
          client.state.error?.code ?? '',
        )
      ) {
        client.connect();
      }
    };
    connect();
    window.addEventListener('online', connect);
    document.addEventListener('visibilitychange', onVisible);
    return () => {
      window.removeEventListener('online', connect);
      document.removeEventListener('visibilitychange', onVisible);
      unwatch();
      client.close();
    };
  }, [client]);
  return connection;
}

export function useSessionActivity(client: RuntimeClient) {
  const [tracker] = useState(() => new SessionActivityTracker());
  const [badges, setBadges] = useState<ReadonlyMap<string, ActivityBadge>>(() => new Map());
  useEffect(() => {
    let previous: typeof client.state.activity;
    let ready: boolean | undefined;
    return client.watchState((connection) => {
      const nextReady = connection.status === 'ready';
      if (connection.activity === previous && nextReady === ready) return;
      previous = connection.activity;
      ready = nextReady;
      setBadges(tracker.update(connection.activity, nextReady));
    });
  }, [client, tracker]);
  const markRead = useCallback(
    (sessionId: string, turnId: string, status: SessionActivity['status']) => {
      const next = tracker.read(sessionId, turnId, status);
      if (next) setBadges(next);
    },
    [tracker],
  );
  return { badges, markRead };
}

export function useSessions(client: RuntimeClient, available: boolean) {
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [listError, setListError] = useState('');
  const [listing, setListing] = useState(true);
  const generation = useRef(0);
  const invalidate = useCallback(() => {
    generation.current++;
  }, []);

  const putSession = useCallback<PutSession>((session) => {
    setSessions((current) => {
      const found = current.findIndex((item) => item.sessionId === session.sessionId);
      if (found < 0) return [session, ...current];
      if (current[found] === session) return current;
      return current.map((item) => (item.sessionId === session.sessionId ? session : item));
    });
  }, []);

  const loadPage = useCallback(
    async (cursor: string | null) => {
      if (!available) return;
      const request = ++generation.current;
      setListing(true);
      setListError('');
      try {
        const result = await client.list({ archived: false, ...(cursor ? { cursor } : {}) });
        if (request !== generation.current) return;
        setSessions((current) => {
          const failed = new Set(
            result.profileStatus
              ?.filter(({ historyUnavailable }) => historyUnavailable)
              .map(({ profileId }) => profileId),
          );
          const retained = cursor
            ? current
            : current.filter(({ profileId }) => failed.has(profileId));
          const contents = new Map(retained.map((session) => [session.sessionId, session]));
          for (const session of result.sessions) {
            contents.set(session.sessionId, session);
          }
          return [...contents.values()];
        });
        setCursor(result.nextCursor ?? null);
      } catch (error) {
        if (request === generation.current) {
          setListError(error instanceof Error ? error.message : '无法读取会话列表');
        }
      } finally {
        if (request === generation.current) setListing(false);
      }
    },
    [available, client],
  );

  useEffect(() => {
    let active = available;
    queueMicrotask(() => {
      if (active) void loadPage(null);
    });
    return () => {
      active = false;
      invalidate();
    };
  }, [available, invalidate, loadPage]);

  return { sessions, cursor, listError, listing: available && listing, putSession, loadPage };
}

export function useSession(client: RuntimeClient, id: string | null, putSession: PutSession) {
  const [current, setCurrent] = useState<{ id: string; view: SubscriptionState } | null>(null);
  const [retry, setRetry] = useState(0);

  useEffect(() => {
    if (!id) return;
    let active = true;
    const unsubscribe = client.subscribe(id, (view) => {
      if (!active) return;
      setCurrent({ id, view });
      if (view.snapshot) putSession(view.snapshot.session);
    });
    return () => {
      active = false;
      unsubscribe();
    };
  }, [client, id, putSession, retry]);

  return {
    view: current?.id === id ? current.view : undefined,
    retry: () => setRetry((count) => count + 1),
  };
}

export async function waitForSnapshot(client: RuntimeClient, id: string): Promise<SessionSnapshot> {
  let unsubscribe: (() => void) | undefined;
  let deadline: ReturnType<typeof setTimeout> | undefined;
  try {
    return await new Promise<SessionSnapshot>((resolve, reject) => {
      deadline = setTimeout(() => reject(new Error('等待会话就绪超时')), 10_000);
      unsubscribe = client.subscribe(id, (view) => {
        if (view.status === 'ready' && view.snapshot) resolve(view.snapshot);
        if (view.status === 'error') reject(view.error ?? new Error('无法打开会话'));
      });
    });
  } finally {
    if (deadline !== undefined) clearTimeout(deadline);
    unsubscribe?.();
  }
}
