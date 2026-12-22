export const usesLocalModel = import.meta.env.VITE_OMUVO_DEV_AGENT === 'ollama';
export const agentName = usesLocalModel ? 'Ollama' : 'Codex';
