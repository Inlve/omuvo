import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { RuntimeClient } from '@omuvo/client';
import type { AgentInspectResult, AgentProfile } from '@omuvo/protocol/v1';

type Inspection =
  { status: 'pending' | 'failed' } | { status: 'ready'; result: AgentInspectResult };

export function useAgentInspection(
  client: RuntimeClient,
  draftKey: string,
  profile: Pick<AgentProfile, 'profileId' | 'agentKind'> | undefined,
  permitted: boolean,
) {
  const profileId = profile?.profileId;
  const agentKind = profile?.agentKind;
  const scope = useMemo(
    () => ({ draftKey, profileId, agentKind, permitted }),
    [draftKey, profileId, agentKind, permitted],
  );
  const latest = useRef(scope);
  const request = useRef(0);
  const epoch = useRef(0);
  const [connectionEpoch, setConnectionEpoch] = useState(0);
  const [stored, setStored] = useState<{ scope: typeof scope; epoch: number; data: Inspection }>();

  useLayoutEffect(() => {
    latest.current = scope;
  }, [scope]);

  useEffect(() => {
    let wasReady = client.state.status === 'ready';
    return client.watchState(({ status }) => {
      const isReady = status === 'ready';
      if (wasReady && !isReady) setConnectionEpoch(++epoch.current);
      wasReady = isReady;
    });
  }, [client]);

  function inspect() {
    if (!profileId || !permitted) return;
    const ticket = ++request.current;
    const expectedEpoch = epoch.current;
    const save = (data: Inspection) => {
      if (ticket === request.current && latest.current === scope && epoch.current === expectedEpoch)
        setStored({ scope, epoch: expectedEpoch, data });
    };
    save({ status: 'pending' });
    void client.inspect(profileId).then(
      (result) => save({ status: 'ready', result }),
      () => save({ status: 'failed' }),
    );
  }

  const inspection =
    stored?.scope === scope && stored.epoch === connectionEpoch ? stored.data : undefined;
  return { inspect, inspection, isCurrentConnection: () => epoch.current === connectionEpoch };
}
