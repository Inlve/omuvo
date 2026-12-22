import type { SessionSummary } from '@omuvo/protocol/v1';

type AgentIdentity = Pick<SessionSummary, 'agentKind' | 'profileId'>;

const agentLabels = new Map([
  ['codex', 'Codex'],
  ['claude', 'Claude Code'],
  ['claude-code', 'Claude Code'],
  ['gemini', 'Gemini'],
  ['gemini-cli', 'Gemini'],
  ['ollama', 'Ollama'],
  ['pi', 'Pi'],
]);

export function describeAgent(agent: AgentIdentity | undefined, localModelFixture: boolean) {
  if (!agent) return 'Agent';
  const kind = agent.agentKind.trim();
  if (localModelFixture && kind === 'codex' && agent.profileId === 'codex') return 'Ollama';
  return agentLabels.get(kind) ?? (kind || 'Agent');
}
