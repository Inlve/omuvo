import type { ConnectionState, SubscriptionState } from '@omuvo/client';
import type { Capability } from '@omuvo/protocol/v1';

export function hasRuntimeCapability(connection: ConnectionState, capability: Capability) {
  return connection.status === 'ready' && connection.capabilities.includes(capability);
}

export function sessionActions({
  connection,
  view,
  existingSession,
  locked,
  receiptChecked,
}: {
  connection: ConnectionState;
  view?: SubscriptionState;
  existingSession: boolean;
  locked: boolean;
  receiptChecked: boolean;
}) {
  const turn = view?.snapshot?.turn;
  const running =
    turn?.status === 'starting' || turn?.status === 'running' || turn?.status === 'stopping';
  const connected = connection.status === 'ready';
  const ready = connected && view?.status === 'ready' && Boolean(view.snapshot);
  const canStart = hasRuntimeCapability(connection, 'Turn.start');
  return {
    running,
    mayRelease:
      receiptChecked &&
      locked &&
      connected &&
      (!existingSession || (ready && turn?.status !== 'unknown')),
    maySend:
      !locked &&
      canStart &&
      (existingSession
        ? ready && turn?.status !== 'unknown'
        : hasRuntimeCapability(connection, 'Session.create')),
    mayStop:
      !locked &&
      ready &&
      running &&
      turn?.status !== 'stopping' &&
      hasRuntimeCapability(connection, 'Turn.stop'),
    mayRespond: !locked && ready && hasRuntimeCapability(connection, 'Interaction.respond'),
    mayQueryReceipt: hasRuntimeCapability(connection, 'Operation.get'),
    readOnly: connected && !canStart,
  };
}
