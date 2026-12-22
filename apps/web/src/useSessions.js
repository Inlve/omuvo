import { useCallback, useEffect, useRef, useState } from 'react';
import { request, sessionPath } from './api.js';

export function useSessions() {
  const [sessions, setSessions] = useState([]);
  const [cursor, setCursor] = useState(null);
  const [listError, setListError] = useState('');
  const [listing, setListing] = useState(true);

  const putSession = useCallback(session => {
    setSessions(current => {
      const found = current.findIndex(item => item.id === session.id);
      if (found < 0) return [session, ...current];
      return current.map(item => item.id === session.id ? session : item);
    });
  }, []);

  async function loadPage(cursor, signal) {
    setListing(true);
    setListError('');
    try {
      const params = new URLSearchParams({ archived: 'false' });
      if (cursor) params.set('cursor', cursor);
      const result = await request(`/sessions?${params}`, { signal });
      setSessions(current => {
        const contents = new Map(current.map(session => [session.id, session]));
        for (const session of result.sessions) contents.set(session.id, contents.get(session.id) || session);
        return [...contents.values()];
      });
      setCursor(result.nextCursor || null);
    } catch (error) {
      if (error.name !== 'AbortError') setListError(error.message);
    } finally {
      if (!signal?.aborted) setListing(false);
    }
  }

  useEffect(() => {
    const controller = new AbortController();
    void loadPage(null, controller.signal);
    return () => controller.abort();
  }, []);

  return { sessions, cursor, listError, listing, putSession, loadPage };
}

export function useSession(id, putSession) {
  const [state, setState] = useState(null);
  const [connection, setConnection] = useState(null);
  const [readError, setReadError] = useState(null);
  const [retry, setRetry] = useState(0);
  const refresh = useRef(null);

  useEffect(() => {
    if (!id) return;
    let active = true;
    let latestRevision = -Infinity;
    const controller = new AbortController();
    const stream = new EventSource(`/api${sessionPath(id, '/events')}`);
    setState(null);
    setReadError(null);
    setConnection({ id, status: 'connecting' });

    function accept(snapshot) {
      if (!active || snapshot.session?.id !== id) return;
      if (snapshot.revision < latestRevision) return;
      latestRevision = snapshot.revision;
      setReadError(null);
      setState(snapshot);
      putSession(snapshot.session);
    }

    async function read() {
      try {
        accept(await request(sessionPath(id), { signal: controller.signal }));
      } catch (error) {
        if (active && latestRevision === -Infinity) setReadError({ id, message: error.message });
      }
    }
    refresh.current = { id, read };
    void read();
    stream.onmessage = event => {
      if (!active) return;
      try {
        accept(JSON.parse(event.data));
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
    state: state?.session?.id === id ? state : null,
    connection: connection?.id === id ? connection.status : null,
    readError: readError?.id === id ? readError.message : '',
    refresh(id) {
      if (refresh.current?.id === id) return refresh.current.read();
    },
    reconnect() { setRetry(count => count + 1); },
  };
}
