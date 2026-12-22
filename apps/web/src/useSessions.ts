import { useCallback, useEffect, useRef, useState } from 'react';
import { errorMessage, sessionsApi } from '@omuvo/client';
import type { SessionSnapshot, SessionSummary } from '@omuvo/protocol';

type PutSession = (session: SessionSummary) => void;
type Connection = { id: string; status: 'connecting' | 'connected' | 'reconnecting' };

export function useSessions() {
  const [sessions, setSessions] = useState<SessionSummary[]>([]);
  const [cursor, setCursor] = useState<string | null>(null);
  const [listError, setListError] = useState('');
  const [listing, setListing] = useState(true);

  const putSession = useCallback<PutSession>((session) => {
    setSessions((current) => {
      const found = current.findIndex((item) => item.id === session.id);
      if (found < 0) return [session, ...current];
      return current.map((item) => (item.id === session.id ? session : item));
    });
  }, []);

  const fetchPage = useCallback(async (cursor: string | null, signal?: AbortSignal) => {
    try {
      const result = await sessionsApi.list(cursor, signal);
      setSessions((current) => {
        const contents = new Map(current.map((session) => [session.id, session]));
        for (const session of result.sessions)
          contents.set(session.id, contents.get(session.id) || session);
        return [...contents.values()];
      });
      setCursor(result.nextCursor || null);
    } catch (error) {
      if (!signal?.aborted) setListError(errorMessage(error));
    } finally {
      if (!signal?.aborted) setListing(false);
    }
  }, []);

  async function loadPage(cursor: string | null) {
    setListing(true);
    setListError('');
    await fetchPage(cursor);
  }

  useEffect(() => {
    const controller = new AbortController();
    queueMicrotask(() => {
      if (!controller.signal.aborted) void fetchPage(null, controller.signal);
    });
    return () => controller.abort();
  }, [fetchPage]);

  return { sessions, cursor, listError, listing, putSession, loadPage };
}

export function useSession(id: string | null, putSession: PutSession) {
  const [state, setState] = useState<SessionSnapshot | null>(null);
  const [connection, setConnection] = useState<Connection | null>(null);
  const [readError, setReadError] = useState<{ id: string; message: string } | null>(null);
  const [selectedId, setSelectedId] = useState(id);
  const [retry, setRetry] = useState(0);
  const refresh = useRef<{ id: string; read: () => Promise<void> } | null>(null);

  function resetView() {
    setState(null);
    setReadError(null);
    setConnection(null);
  }

  if (selectedId !== id) {
    setSelectedId(id);
    resetView();
  }

  useEffect(() => {
    if (!id) return;
    const sessionId = id;
    let active = true;
    let latestRevision = -Infinity;
    const controller = new AbortController();
    const stream = sessionsApi.subscribe(sessionId);

    function accept(snapshot: SessionSnapshot) {
      if (!active || snapshot.session.id !== sessionId) return;
      if (snapshot.revision < latestRevision) return;
      latestRevision = snapshot.revision;
      setReadError(null);
      setState(snapshot);
      putSession(snapshot.session);
    }

    async function read() {
      try {
        accept(await sessionsApi.read(sessionId, controller.signal));
      } catch (error) {
        if (active && latestRevision === -Infinity)
          setReadError({ id: sessionId, message: errorMessage(error) });
      }
    }
    refresh.current = { id, read };
    void read();
    stream.onmessage = (event) => {
      if (!active) return;
      try {
        accept(sessionsApi.parseSnapshot(event.data));
        setConnection({ id, status: 'connected' });
      } catch {
        setReadError({ id, message: '无法解析会话更新' });
      }
    };
    stream.onerror = () => {
      if (active) setConnection({ id, status: 'reconnecting' });
    };
    return () => {
      active = false;
      controller.abort();
      stream.close();
      refresh.current = null;
    };
  }, [id, putSession, retry]);

  return {
    state: state?.session.id === id ? state : null,
    connection: connection?.id === id ? connection.status : null,
    readError: readError?.id === id ? readError.message : '',
    refresh(id: string) {
      if (refresh.current?.id === id) return refresh.current.read();
    },
    reconnect() {
      resetView();
      setRetry((count) => count + 1);
    },
  };
}
