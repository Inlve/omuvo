export interface RuntimeStatus {
  available: boolean;
  error?: string;
}

export interface SessionSummary {
  id: string;
  title: string;
  cwd?: string;
  agent?: string;
  createdAt?: number;
  updatedAt?: number;
}

export interface SessionList {
  sessions: SessionSummary[];
  nextCursor: string | null;
}

export interface TimelineEntry {
  id: string;
  kind: string;
  text: string;
  title?: string;
  status?: string | null;
}

export interface Question {
  id: string;
  question: string;
  header: string;
  isOther: boolean;
  isSecret: boolean;
  options: { label: string; description: string }[] | null;
}

export interface Interaction {
  id: string;
  kind: 'approval' | 'input';
  title: string;
  reason: string;
  questions?: Question[];
}

export type InteractionResponse =
  | { requestId: string; decision: 'accept' | 'decline' | 'cancel' }
  | { requestId: string; answers: Record<string, string[]> };

export interface SessionSnapshot {
  session: SessionSummary;
  items: TimelineEntry[];
  running: boolean;
  turnId: string | null;
  error: string | null;
  requests: Interaction[];
  revision: number;
}

export function isObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function optionalString(value: unknown) {
  return value === undefined || typeof value === 'string';
}

function nullableString(value: unknown) {
  return value === null || typeof value === 'string';
}

function optionalNumber(value: unknown) {
  return value === undefined || (typeof value === 'number' && Number.isFinite(value));
}

export function isRuntimeStatus(value: unknown): value is RuntimeStatus {
  return isObject(value) && typeof value.available === 'boolean' && optionalString(value.error);
}

export function isSessionSummary(value: unknown): value is SessionSummary {
  return (
    isObject(value) &&
    typeof value.id === 'string' &&
    typeof value.title === 'string' &&
    optionalString(value.cwd) &&
    optionalString(value.agent) &&
    optionalNumber(value.createdAt) &&
    optionalNumber(value.updatedAt)
  );
}

export function isSessionList(value: unknown): value is SessionList {
  return (
    isObject(value) &&
    Array.isArray(value.sessions) &&
    value.sessions.every(isSessionSummary) &&
    nullableString(value.nextCursor)
  );
}

function isTimelineEntry(value: unknown): value is TimelineEntry {
  return (
    isObject(value) &&
    typeof value.id === 'string' &&
    typeof value.kind === 'string' &&
    typeof value.text === 'string' &&
    optionalString(value.title) &&
    (value.status === undefined || nullableString(value.status))
  );
}

function isQuestionOption(value: unknown): value is NonNullable<Question['options']>[number] {
  return (
    isObject(value) && typeof value.label === 'string' && typeof value.description === 'string'
  );
}

function isQuestion(value: unknown): value is Question {
  return (
    isObject(value) &&
    typeof value.id === 'string' &&
    typeof value.question === 'string' &&
    typeof value.header === 'string' &&
    typeof value.isOther === 'boolean' &&
    typeof value.isSecret === 'boolean' &&
    (value.options === null ||
      (Array.isArray(value.options) && value.options.every(isQuestionOption)))
  );
}

function isInteraction(value: unknown): value is Interaction {
  return (
    isObject(value) &&
    typeof value.id === 'string' &&
    (value.kind === 'approval' || value.kind === 'input') &&
    typeof value.title === 'string' &&
    typeof value.reason === 'string' &&
    (value.questions === undefined ||
      (Array.isArray(value.questions) && value.questions.every(isQuestion)))
  );
}

export function isSessionSnapshot(value: unknown): value is SessionSnapshot {
  return (
    isObject(value) &&
    isSessionSummary(value.session) &&
    Array.isArray(value.items) &&
    value.items.every(isTimelineEntry) &&
    typeof value.running === 'boolean' &&
    nullableString(value.turnId) &&
    nullableString(value.error) &&
    Array.isArray(value.requests) &&
    value.requests.every(isInteraction) &&
    typeof value.revision === 'number' &&
    Number.isSafeInteger(value.revision) &&
    value.revision >= 0
  );
}
