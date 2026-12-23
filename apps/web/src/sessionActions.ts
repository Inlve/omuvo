import type { ConnectionState, SubscriptionState } from '@omuvo/client';
import type { AgentProfile, Capability } from '@omuvo/protocol/v1';

export function hasRuntimeCapability(connection: ConnectionState, capability: Capability) {
  return connection.status === 'ready' && connection.capabilities.includes(capability);
}

export function hasAgentCapability(
  connection: ConnectionState,
  agent: Pick<AgentProfile, 'profileId' | 'agentKind'> | undefined,
  capability: Capability,
) {
  if (!hasRuntimeCapability(connection, capability)) return false;
  if (connection.profileStatus === undefined) return true;
  const status = connection.profileStatus.find(
    ({ profileId, agentKind }) => profileId === agent?.profileId && agentKind === agent?.agentKind,
  );
  return Boolean(status?.available && status.capabilities.includes(capability));
}

export function sessionActions({
  connection,
  agent,
  view,
  existingSession,
  locked,
  receiptChecked,
}: {
  connection: ConnectionState;
  agent?: Pick<AgentProfile, 'profileId' | 'agentKind'>;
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
  const canStart = hasAgentCapability(connection, agent, 'Turn.start');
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
        : hasAgentCapability(connection, agent, 'Session.create') &&
          hasAgentCapability(connection, agent, 'Session.subscribe')),
    mayContinueAfterUnknown:
      ready &&
      turn?.status === 'unknown' &&
      connection.profileStatus !== undefined &&
      canStart &&
      hasAgentCapability(connection, agent, 'Turn.continueAfterUnknown'),
    mayStop:
      !locked &&
      ready &&
      running &&
      turn?.status !== 'stopping' &&
      hasAgentCapability(connection, agent, 'Turn.stop'),
    mayRespond: !locked && ready && hasAgentCapability(connection, agent, 'Interaction.respond'),
    mayQueryReceipt: hasRuntimeCapability(connection, 'Operation.get'),
    readOnly: connected && !canStart,
  };
}
