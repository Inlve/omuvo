import type { AgentInspectResult, AgentProfile, SessionSnapshot } from '@omuvo/protocol/v1';

export function sessionModel(snapshot?: SessionSnapshot) {
  const turn = snapshot?.turn;
  if (turn?.reportedModel) {
    const active =
      turn.status === 'starting' || turn.status === 'running' || turn.status === 'stopping';
    return { source: active ? 'activeModel' : 'lastModel', name: turn.reportedModel } as const;
  }
  if (snapshot?.session.configuredModel) {
    return { source: 'configuredModel', name: snapshot.session.configuredModel } as const;
  }
  return undefined;
}

type ProfileIdentity = Pick<AgentProfile, 'profileId' | 'agentKind'>;

export type ModelSelection = ProfileIdentity & { model: string; effort?: string };

export function resolveModelSelection(
  selected: ModelSelection,
  profile: ProfileIdentity | undefined,
  catalog: AgentInspectResult | undefined,
  image: boolean,
) {
  if (
    !profile ||
    selected.profileId !== profile.profileId ||
    selected.agentKind !== profile.agentKind ||
    catalog?.profileId !== profile.profileId ||
    (catalog.modelStatus !== 'available' && catalog.modelStatus !== 'partial')
  )
    return undefined;
  const match = catalog.models.find(({ model }) => model === selected.model);
  if (
    !match ||
    (selected.effort && !match.efforts.includes(selected.effort)) ||
    (image && !match.image)
  )
    return undefined;
  return { model: selected.model, ...(selected.effort ? { effort: selected.effort } : {}) };
}
