import type { SessionActivity } from '@omuvo/protocol/v1';

export type ActivityBadge = {
  kind?: 'running' | 'approval' | 'input' | 'unknown' | 'failed' | 'pending';
  unread: boolean;
};

function live(status: SessionActivity['status']) {
  return status === 'starting' || status === 'running' || status === 'stopping';
}

function result(status: SessionActivity['status']) {
  return status === 'completed' || status === 'failed';
}

export class SessionActivityTracker {
  private current = new Map<string, Readonly<SessionActivity>>();
  private readonly unread = new Map<string, string>();
  private pending = new Set<string>();
  private connected = false;

  update(activity: readonly Readonly<SessionActivity>[] | undefined, ready: boolean) {
    this.connected = ready && activity !== undefined;
    if (activity === undefined) {
      if (ready) {
        this.current.clear();
        this.pending.clear();
        this.unread.clear();
      } else if (this.current.size) {
        this.pending = new Set(
          [...this.current].filter(([, entry]) => live(entry.status)).map(([id]) => id),
        );
      }
      return this.badges(false);
    }
    const next = new Map(activity.map((entry) => [entry.sessionId, entry]));
    for (const sessionId of this.unread.keys()) {
      if (!next.has(sessionId)) this.unread.delete(sessionId);
    }
    for (const entry of activity) {
      const previous = this.current.get(entry.sessionId);
      if (
        entry.turnId &&
        result(entry.status) &&
        previous?.turnId === entry.turnId &&
        (live(previous.status) || previous.status === 'unknown')
      ) {
        this.unread.delete(entry.sessionId);
        this.unread.set(entry.sessionId, entry.turnId);
      }
    }
    while (this.unread.size > 96) {
      const oldest = this.unread.keys().next();
      if (oldest.done) break;
      this.unread.delete(oldest.value);
    }
    this.current = next;
    this.pending.clear();
    return this.badges(this.connected);
  }

  read(sessionId: string, turnId: string, status: SessionActivity['status']) {
    if (!this.unread.has(sessionId)) return;
    const current = this.current.get(sessionId);
    if (current?.turnId !== turnId || current.status !== status) return;
    this.unread.delete(sessionId);
    return this.badges(this.connected);
  }

  private badges(connected: boolean): ReadonlyMap<string, ActivityBadge> {
    const badges = new Map<string, ActivityBadge>();
    for (const sessionId of this.unread.keys()) badges.set(sessionId, { unread: true });
    for (const sessionId of this.pending) {
      badges.set(sessionId, { kind: 'pending', unread: this.unread.has(sessionId) });
    }
    if (connected) {
      for (const [sessionId, entry] of this.current) {
        const kind =
          entry.attention ??
          (live(entry.status)
            ? 'running'
            : entry.status === 'failed' || entry.status === 'unknown'
              ? entry.status
              : undefined);
        if (kind) badges.set(sessionId, { kind, unread: this.unread.has(sessionId) });
      }
    }
    return badges;
  }
}
