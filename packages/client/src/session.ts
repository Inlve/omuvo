import { MAX_CONTROL_MESSAGE_BYTES, type Change, type SessionSnapshot } from '@omuvo/protocol/v1';

const encoder = new TextEncoder();

function distinct(values: string[]): boolean {
  return new Set(values).size === values.length;
}

function freezeProjection(value: unknown): void {
  if (typeof value !== 'object' || value === null || Object.isFrozen(value)) return;
  for (const child of Object.values(value) as unknown[]) freezeProjection(child);
  Object.freeze(value);
}

export function validSnapshot(snapshot: SessionSnapshot, sessionId: string): boolean {
  if (
    snapshot.session.sessionId !== sessionId ||
    !distinct(snapshot.timeline.items.map((item) => item.itemId)) ||
    !distinct(snapshot.interactions.map((interaction) => interaction.interactionId)) ||
    !snapshot.interactions.every((interaction) => interaction.turnId === snapshot.turn?.turnId) ||
    encoder.encode(JSON.stringify(snapshot)).byteLength > MAX_CONTROL_MESSAGE_BYTES
  )
    return false;
  freezeProjection(snapshot);
  return true;
}

export function applyChanges(
  snapshot: SessionSnapshot,
  changes: Change[],
): SessionSnapshot | undefined {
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
