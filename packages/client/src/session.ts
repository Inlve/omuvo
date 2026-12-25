import { MAX_CONTROL_MESSAGE_BYTES, type Change, type SessionSnapshot } from '@omuvo/protocol/v1';

const encoder = new TextEncoder();
const snapshotBytes = new WeakMap<SessionSnapshot, number>();

function distinct(values: string[]): boolean {
  return new Set(values).size === values.length;
}

function freezeProjection(value: unknown): void {
  if (typeof value !== 'object' || value === null || Object.isFrozen(value)) return;
  for (const child of Object.values(value) as unknown[]) freezeProjection(child);
  Object.freeze(value);
}

export function validSnapshot(
  snapshot: SessionSnapshot,
  sessionId: string,
  knownBytes?: number,
): boolean {
  const bytes = knownBytes ?? encoder.encode(JSON.stringify(snapshot)).byteLength;
  if (
    snapshot.session.sessionId !== sessionId ||
    !distinct(snapshot.timeline.items.map((item) => item.itemId)) ||
    !distinct(snapshot.interactions.map((interaction) => interaction.interactionId)) ||
    !snapshot.interactions.every((interaction) => interaction.turnId === snapshot.turn?.turnId) ||
    bytes > MAX_CONTROL_MESSAGE_BYTES
  )
    return false;
  freezeProjection(snapshot);
  snapshotBytes.set(snapshot, bytes);
  return true;
}

function applyTextAppendsFast(
  snapshot: SessionSnapshot,
  changes: Extract<Change, { kind: 'item_text_appended' }>[],
  baseBytes: number,
): SessionSnapshot | undefined {
  let bytes = baseBytes;
  const items = [...snapshot.timeline.items];
  const touched = new Set<number>();
  for (const change of changes) {
    const index = items.findIndex((item) => item.itemId === change.itemId);
    const item = items[index];
    if (!item || !('text' in item) || typeof item.text !== 'string') return undefined;
    const added = encoder.encode(JSON.stringify(change.text)).byteLength - 2;
    const truncatedDelta = item.truncated === change.truncated ? 0 : change.truncated ? -1 : 1;
    bytes += added + truncatedDelta;
    if (bytes > MAX_CONTROL_MESSAGE_BYTES) return undefined;
    items[index] = {
      ...item,
      text: item.text + change.text,
      truncated: change.truncated,
    };
    touched.add(index);
  }
  for (const index of touched) Object.freeze(items[index]);
  Object.freeze(items);
  const timeline = Object.freeze({ ...snapshot.timeline, items });
  const next = Object.freeze({ ...snapshot, timeline });
  snapshotBytes.set(next, bytes);
  return next;
}

export function applyChanges(
  snapshot: SessionSnapshot,
  changes: Change[],
): SessionSnapshot | undefined {
  const cachedBytes = snapshotBytes.get(snapshot);
  if (
    cachedBytes !== undefined &&
    changes.length > 0 &&
    changes.every(
      (change): change is Extract<Change, { kind: 'item_text_appended' }> =>
        change.kind === 'item_text_appended',
    )
  ) {
    const items = snapshot.timeline.items;
    const canFastPath = changes.every((change) => {
      const item = items.find((entry) => entry.itemId === change.itemId);
      return item !== undefined && 'text' in item && typeof item.text === 'string';
    });
    if (canFastPath) {
      return applyTextAppendsFast(snapshot, changes, cachedBytes);
    }
  }
  const next = {
    ...snapshot,
    interactions: [...snapshot.interactions],
    timeline: { ...snapshot.timeline, items: [...snapshot.timeline.items] },
  };
  for (const change of changes) {
    const items = next.timeline.items;
    switch (change.kind) {
      case 'session_updated':
        if (change.session.sessionId !== snapshot.session.sessionId) return undefined;
        next.session = change.session;
        next.revision = change.revision;
        break;
      case 'turn_set':
        next.turn = change.turn;
        next.revision = change.revision;
        break;
      case 'item_upserted': {
        const index = items.findIndex((item) => item.itemId === change.item.itemId);
        if (index < 0) {
          items.push(change.item);
        } else {
          if (items[index].turnId !== change.item.turnId) {
            return undefined;
          }
          items[index] = change.item;
        }
        break;
      }
      case 'item_text_appended': {
        const index = items.findIndex((item) => item.itemId === change.itemId);
        const item = items[index];
        if (!item || !('text' in item)) return undefined;
        items[index] = {
          ...item,
          text: (item.text ?? '') + change.text,
          truncated: change.truncated,
        };
        break;
      }
      case 'timeline_trimmed': {
        const trimmed = new Set(change.itemIds);
        next.timeline.items = items.filter((item) => !trimmed.has(item.itemId));
        next.timeline.earlier = change.earlier;
        break;
      }
      case 'interaction_opened':
        if (
          next.interactions.some((item) => item.interactionId === change.interaction.interactionId)
        ) {
          return undefined;
        }
        next.interactions.push(change.interaction);
        break;
      case 'interaction_closed':
        next.interactions = next.interactions.filter(
          (item) => item.interactionId !== change.interactionId,
        );
        break;
    }
  }
  return validSnapshot(next, snapshot.session.sessionId) ? next : undefined;
}
