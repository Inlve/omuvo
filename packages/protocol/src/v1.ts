import { Validator } from '@cfworker/json-schema';
import type { Schema } from '@cfworker/json-schema';
import schema from '../schema/v1.json' with { type: 'json' };
import {
  ERROR_REASON_CODES,
  MAX_AGENT_COMMANDS,
  MAX_AGENT_EFFORTS,
  MAX_AGENT_MODELS,
  MAX_AGENT_OPTION_BYTES,
  MAX_CONTROL_DEPTH,
  MAX_CONTROL_MESSAGE_BYTES,
  MAX_HISTORY_PAGE_BYTES,
  MAX_HISTORY_PAGE_ITEMS,
  MAX_IMAGE_BYTES,
  MAX_PROMPT_BYTES,
  MAX_SAVED_ASSIGNMENTS,
  MAX_SAVED_DRAFTS,
  MAX_SAVED_LABEL_BYTES,
  MAX_SAVED_OFFSET,
  MAX_SAVED_POSITIONS,
  MAX_SAVED_PROJECTS,
  MAX_SAVED_WORKSPACES,
  MAX_WORKBENCH_STATE_BYTES,
  RECEIPT_REQUIRED_CAPABILITIES,
} from './v1.generated.ts';
import type {
  Capability,
  ErrorReason,
  Message,
  ProfileStatus,
  SavedLayout,
  SessionActivity,
  WorkbenchState,
} from './v1.generated.ts';

export {
  AGENT_PROFILE_STATUS_CAPABILITY,
  MAX_AGENT_COMMANDS,
  MAX_AGENT_EFFORTS,
  MAX_AGENT_MODELS,
  MAX_AGENT_OPTION_BYTES,
  MAX_CONTROL_DEPTH,
  MAX_CONTROL_MESSAGE_BYTES,
  MAX_HISTORY_PAGE_BYTES,
  MAX_HISTORY_PAGE_ITEMS,
  MAX_IMAGE_BYTES,
  MAX_IMAGE_DIMENSION,
  MAX_PROMPT_BYTES,
  MAX_SAVED_ASSIGNMENTS,
  MAX_SAVED_DRAFTS,
  MAX_SAVED_LABEL_BYTES,
  MAX_SAVED_OFFSET,
  MAX_SAVED_POSITIONS,
  MAX_SAVED_PROJECTS,
  MAX_SAVED_WORKSPACES,
  MAX_WORKBENCH_STATE_BYTES,
  SESSION_ACTIVITY_CAPABILITY,
  SESSION_MODEL_CAPABILITY,
} from './v1.generated.ts';
export type * from './v1.generated.ts';

const decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
const encoder = new TextEncoder();
const validator = new Validator(schema as Schema, '2020-12', true);
const largestSequence = '18446744073709551615';

function invalidRequest(): never {
  throw new Error('invalid_request');
}

function parseControlJsonText(text: string): unknown {
  const token =
    /[ \t\r\n]*("(?:[^"\\]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"|[{}[\]:,]|true|false|null|-?(?:0|[1-9][0-9]*))/y;
  let next = token.exec(text);
  let offset = 0;

  function take(): string {
    if (!next) {
      return invalidRequest();
    }
    const value = next[1];
    offset = token.lastIndex;
    next = token.exec(text);
    return value;
  }

  function expect(expected: string): void {
    if (take() !== expected) {
      invalidRequest();
    }
  }

  function stringValue(raw: string): string {
    const value: string = JSON.parse(raw);
    if (!value.isWellFormed()) {
      invalidRequest();
    }
    return value;
  }

  function scanObject(depth: number): void {
    if (next?.[1] !== '}') {
      const keys = new Set<string>();
      do {
        const raw = take();
        if (!raw.startsWith('"')) {
          invalidRequest();
        }
        const key = stringValue(raw);
        if (keys.has(key)) {
          invalidRequest();
        }
        keys.add(key);
        expect(':');
        scanValue(depth);
        if (next?.[1] !== ',') {
          break;
        }
        take();
      } while (next);
    }
    expect('}');
  }

  function scanArray(depth: number): void {
    if (next?.[1] !== ']') {
      do {
        scanValue(depth);
        if (next?.[1] !== ',') {
          break;
        }
        take();
      } while (next);
    }
    expect(']');
  }

  function scanValue(depth: number): void {
    const value = take();
    if (value === '{' || value === '[') {
      if (depth >= MAX_CONTROL_DEPTH) {
        invalidRequest();
      }
      if (value === '{') {
        scanObject(depth + 1);
      } else {
        scanArray(depth + 1);
      }
    } else if (value.startsWith('"')) {
      stringValue(value);
    } else if (/^-?[0-9]/u.test(value)) {
      if (value === '-0' || !Number.isSafeInteger(Number(value))) {
        invalidRequest();
      }
    } else if (value !== 'true' && value !== 'false' && value !== 'null') {
      invalidRequest();
    }
  }

  scanValue(0);
  if (!/^[ \r\n\t]*$/u.test(text.slice(offset))) {
    return invalidRequest();
  }
  return JSON.parse(text);
}

function validTimestamp(value: string): boolean {
  const date = new Date(value);
  return Number.isFinite(date.getTime()) && date.toISOString() === value;
}

function validScalarConstraints(value: unknown): boolean {
  if (Array.isArray(value)) {
    return value.every(validScalarConstraints);
  }
  if (typeof value !== 'object' || value === null) {
    return true;
  }
  return Object.entries(value).every(([key, entry]: [string, unknown]) => {
    switch (key) {
      case 'reportedModel':
      case 'configuredModel':
        return typeof entry === 'string' && validAgentOption(entry);
      case 'seq':
        return (
          typeof entry === 'string' &&
          /^(?:0|[1-9][0-9]{0,19})$/u.test(entry) &&
          (entry.length < largestSequence.length || entry <= largestSequence)
        );
      case 'createdAt':
      case 'updatedAt':
      case 'expiresAt':
      case 'queryUntil':
        return typeof entry === 'string' && validTimestamp(entry);
      default:
        return validScalarConstraints(entry);
    }
  });
}

function validError(error: { code: string; details?: { reason: ErrorReason } }): boolean {
  return error.details === undefined || ERROR_REASON_CODES[error.details.reason] === error.code;
}

function distinct(values: readonly string[]): boolean {
  return new Set(values).size === values.length;
}

function validCapabilities(capabilities: readonly Capability[]): boolean {
  return (
    distinct(capabilities) &&
    (capabilities.includes('Operation.get') ||
      !capabilities.some((capability) => RECEIPT_REQUIRED_CAPABILITIES.includes(capability)))
  );
}

function validProfileStatus(profiles: readonly ProfileStatus[]): boolean {
  const nonblank = /\P{White_Space}/u;
  return (
    distinct(profiles.map(({ profileId }) => profileId)) &&
    profiles.every(
      ({ agentKind, label, available, capabilities }) =>
        nonblank.test(agentKind) &&
        nonblank.test(label) &&
        (available || capabilities.length === 0) &&
        validCapabilities(capabilities),
    )
  );
}

function validActivity({ turnId, status, attention }: SessionActivity): boolean {
  return (
    (turnId === undefined) === (status === undefined) &&
    (attention === undefined ||
      status === 'starting' ||
      status === 'running' ||
      status === 'stopping')
  );
}

function validImageBase64(encoded: string): boolean {
  const alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  const match = /^([A-Za-z0-9+/]+)(={0,2})$/u.exec(encoded);
  return (
    match !== null &&
    match[0].length === encoded.length &&
    encoded.length % 4 === 0 &&
    (encoded.length / 4) * 3 - match[2].length <= MAX_IMAGE_BYTES &&
    alphabet.indexOf(match[1].at(-1) ?? '') % (1 << (match[2].length * 2)) === 0
  );
}

function validAgentOption(value: string): boolean {
  return (
    encoder.encode(value).byteLength <= MAX_AGENT_OPTION_BYTES &&
    /\P{White_Space}/u.test(value) &&
    !/\p{Cc}/u.test(value)
  );
}

function validTurnOptions(model?: string, effort?: string): boolean {
  return (
    (model === undefined || validAgentOption(model)) &&
    (effort === undefined || (model !== undefined && validAgentOption(effort)))
  );
}

function validSavedLabel(value: string): boolean {
  return (
    encoder.encode(value).byteLength <= MAX_SAVED_LABEL_BYTES &&
    /\P{White_Space}/u.test(value) &&
    !/\p{Cc}/u.test(value)
  );
}

function validSavedLayout(layout: SavedLayout): boolean {
  return (
    layout.sidebarWidth >= 210 &&
    layout.sidebarWidth <= 400 &&
    layout.readingWidth >= 540 &&
    layout.readingWidth <= 960 &&
    ['left', 'right'].includes(layout.sidebarPosition) &&
    ['recent', 'title'].includes(layout.order) &&
    ['enter', 'modifier-enter'].includes(layout.sendShortcut)
  );
}

function validWorkbenchState(state: WorkbenchState): boolean {
  const { assignments, drafts = [], lastSessionId, layout, positions, workspaces } = state;
  const projects = workspaces.flatMap((workspace) => workspace.projects);
  const byId = new Map(workspaces.map((workspace) => [workspace.id, workspace]));
  return (
    validSavedLayout(layout) &&
    workspaces.length <= MAX_SAVED_WORKSPACES &&
    projects.length <= MAX_SAVED_PROJECTS &&
    byId.size === workspaces.length &&
    distinct(projects.map(({ id }) => id)) &&
    [...workspaces, ...projects].every(
      ({ id, name }) => validSavedLabel(id) && validSavedLabel(name),
    ) &&
    assignments.length <= MAX_SAVED_ASSIGNMENTS &&
    distinct(assignments.map(({ sessionId }) => sessionId)) &&
    assignments.every(({ sessionId, workspaceId, projectId }) => {
      const workspace = byId.get(workspaceId);
      return (
        workspace !== undefined &&
        validSavedLabel(sessionId) &&
        (projectId === undefined || workspace.projects.some(({ id }) => id === projectId))
      );
    }) &&
    positions.length <= MAX_SAVED_POSITIONS &&
    distinct(positions.map(({ sessionId }) => sessionId)) &&
    positions.every(
      ({ sessionId, itemId, offset }) =>
        validSavedLabel(sessionId) &&
        validSavedLabel(itemId) &&
        Math.abs(offset) <= MAX_SAVED_OFFSET,
    ) &&
    (lastSessionId === undefined || validSavedLabel(lastSessionId)) &&
    drafts.length <= MAX_SAVED_DRAFTS &&
    distinct(drafts.map(({ sessionId }) => sessionId)) &&
    drafts.every(
      ({ sessionId, text }) =>
        validSavedLabel(sessionId) && encoder.encode(text).byteLength <= MAX_PROMPT_BYTES,
    ) &&
    encoder.encode(JSON.stringify(state)).byteLength <= MAX_WORKBENCH_STATE_BYTES
  );
}

function validMessage(message: Message): boolean {
  if (!validScalarConstraints(message)) {
    return false;
  }
  if (message.kind === 'request' && message.method === 'Protocol.hello') {
    const { supportedVersions, requestedCapabilities } = message.params;
    return (
      supportedVersions.length > 0 && distinct(supportedVersions) && distinct(requestedCapabilities)
    );
  }
  if (message.kind === 'request' && message.method === 'Interaction.respond') {
    const { response } = message.params;
    return (
      response.kind !== 'input' ||
      (response.answers.length > 0 &&
        distinct(response.answers.map((answer) => answer.questionId)) &&
        response.answers.every((answer) => answer.values.length > 0 && distinct(answer.values)))
    );
  }
  if (message.kind === 'request' && message.method === 'Turn.startImage') {
    const { text, pngBase64, model, effort } = message.params;
    return (
      encoder.encode(text).byteLength <= MAX_PROMPT_BYTES &&
      validImageBase64(pngBase64) &&
      validTurnOptions(model, effort)
    );
  }
  if (message.kind === 'request' && message.method === 'Turn.start') {
    const { model, effort } = message.params;
    return validTurnOptions(model, effort);
  }
  if (message.kind === 'request' && message.method === 'Turn.continueAfterUnknown') {
    return encoder.encode(message.params.text).byteLength <= MAX_PROMPT_BYTES;
  }
  if (message.kind === 'request' && message.method === 'Workbench.save') {
    return message.params.state === undefined || validWorkbenchState(message.params.state);
  }
  if (message.kind === 'event') {
    return message.event === 'Session.activity'
      ? validActivity(message.data)
      : message.data.changes.length > 0;
  }
  if (message.kind === 'response') {
    if ('error' in message) {
      return validError(message.error);
    }
    if ('operationId' in message.result) {
      const { status, error, details } = message.result;
      return (
        (details?.interactionId === undefined || details.turnId !== undefined) &&
        (error === undefined ? status !== 'failed' : status === 'failed' && validError(error))
      );
    }
    if ('capabilities' in message.result) {
      const { capabilities, profiles, profileStatus, activity } = message.result;
      return (
        validCapabilities(capabilities) &&
        (profiles === undefined ||
          (profiles.length > 0 &&
            distinct(profiles.map(({ profileId }) => profileId)) &&
            profiles.every(({ agentKind, label }) => agentKind.length > 0 && label.length > 0))) &&
        (profileStatus === undefined ||
          (validProfileStatus(profileStatus) &&
            profileStatus.every((profile) =>
              profile.capabilities.every((capability) => capabilities.includes(capability)),
            ))) &&
        (activity === undefined ||
          (capabilities.includes('Session.list') &&
            capabilities.includes('Session.subscribe') &&
            distinct(activity.map((entry) => entry.sessionId)) &&
            activity.every((entry) => entry.status !== undefined && validActivity(entry))))
      );
    }
    if ('sessions' in message.result) {
      const { profileStatus, sessions } = message.result;
      return (
        (profileStatus === undefined || validProfileStatus(profileStatus)) &&
        sessions.every((session) => session.configuredModel === undefined)
      );
    }
    if ('timeline' in message.result) {
      const { beforeItemId, timeline } = message.result;
      const ids = timeline.items.map(({ itemId }) => itemId);
      return (
        ids.length <= MAX_HISTORY_PAGE_ITEMS &&
        !ids.includes(beforeItemId) &&
        distinct(ids) &&
        encoder.encode(JSON.stringify(timeline.items)).byteLength <= MAX_HISTORY_PAGE_BYTES
      );
    }
    if ('modelStatus' in message.result) {
      const { commands, models, modelStatus } = message.result;
      return (
        commands.length <= MAX_AGENT_COMMANDS &&
        distinct(commands) &&
        commands.every(validAgentOption) &&
        models.length <= MAX_AGENT_MODELS &&
        ((modelStatus !== 'unsupported' && modelStatus !== 'unavailable') || models.length === 0) &&
        distinct(models.map(({ model }) => model)) &&
        models.every(
          ({ model, label, efforts }) =>
            validAgentOption(model) &&
            validAgentOption(label) &&
            efforts.length <= MAX_AGENT_EFFORTS &&
            distinct(efforts) &&
            efforts.every(validAgentOption),
        )
      );
    }
    if ('revision' in message.result) {
      return message.result.state === undefined || validWorkbenchState(message.result.state);
    }
  }
  return true;
}

const ACTIVITY_STATUSES = new Set([
  'starting',
  'running',
  'stopping',
  'completed',
  'stopped',
  'failed',
  'unknown',
]);
const ACTIVITY_ATTENTIONS = new Set(['approval', 'input']);
const ACTIVITY_DATA_KEYS = new Set(['sessionId', 'turnId', 'status', 'attention']);
const SEQUENCE_PATTERN = /^(?:0|[1-9][0-9]{0,19})$/u;

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === 'string' && value.length >= 1;
}

function isValidSequence(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    SEQUENCE_PATTERN.test(value) &&
    (value.length < largestSequence.length || value <= largestSequence)
  );
}

function hasExactKeys(record: Record<string, unknown>, keys: readonly string[]): boolean {
  const own = Object.keys(record);
  if (own.length !== keys.length) return false;
  for (const key of keys) {
    if (!Object.hasOwn(record, key)) return false;
  }
  return true;
}

function isValidHotEvent(value: unknown): value is Message {
  if (!isPlainRecord(value) || value.kind !== 'event') return false;
  if (value.event === 'Session.changed') {
    if (
      !hasExactKeys(value, ['kind', 'event', 'subscriptionId', 'epoch', 'seq', 'cursor', 'data'])
    ) {
      return false;
    }
    if (
      !isNonEmptyString(value.subscriptionId) ||
      !isNonEmptyString(value.epoch) ||
      !isValidSequence(value.seq) ||
      !isNonEmptyString(value.cursor) ||
      !isPlainRecord(value.data) ||
      !hasExactKeys(value.data, ['sessionId', 'changes']) ||
      !isNonEmptyString(value.data.sessionId) ||
      !Array.isArray(value.data.changes) ||
      value.data.changes.length === 0
    ) {
      return false;
    }
    for (const change of value.data.changes) {
      if (
        !isPlainRecord(change) ||
        change.kind !== 'item_text_appended' ||
        !hasExactKeys(change, ['kind', 'itemId', 'text', 'truncated']) ||
        !isNonEmptyString(change.itemId) ||
        typeof change.text !== 'string' ||
        typeof change.truncated !== 'boolean'
      ) {
        return false;
      }
    }
    return true;
  }
  if (value.event === 'Session.activity') {
    if (!hasExactKeys(value, ['kind', 'event', 'data']) || !isPlainRecord(value.data)) {
      return false;
    }
    const data = value.data;
    if (!Object.hasOwn(data, 'sessionId') || !isNonEmptyString(data.sessionId)) {
      return false;
    }
    for (const key of Object.keys(data)) {
      if (!ACTIVITY_DATA_KEYS.has(key)) return false;
    }
    if (Object.hasOwn(data, 'turnId') && !isNonEmptyString(data.turnId)) return false;
    if (
      Object.hasOwn(data, 'status') &&
      (typeof data.status !== 'string' || !ACTIVITY_STATUSES.has(data.status))
    ) {
      return false;
    }
    if (
      Object.hasOwn(data, 'attention') &&
      (typeof data.attention !== 'string' || !ACTIVITY_ATTENTIONS.has(data.attention))
    ) {
      return false;
    }
    return validActivity(data as SessionActivity);
  }
  return false;
}

function validateDecoded(value: unknown): Message {
  if (isValidHotEvent(value)) {
    return value;
  }
  if (validator.validate(value).valid && validMessage(value as Message)) {
    return value as Message;
  }
  return invalidRequest();
}

export function decodeControlText(text: string): Message {
  if (
    text.length > MAX_CONTROL_MESSAGE_BYTES ||
    (text.length * 3 > MAX_CONTROL_MESSAGE_BYTES &&
      encoder.encode(text).byteLength > MAX_CONTROL_MESSAGE_BYTES)
  ) {
    throw new Error('resource_exhausted');
  }
  try {
    return validateDecoded(parseControlJsonText(text));
  } catch {
    return invalidRequest();
  }
}

export function decodeControlMessage(bytes: Uint8Array): Message {
  if (bytes.byteLength > MAX_CONTROL_MESSAGE_BYTES) {
    throw new Error('resource_exhausted');
  }
  try {
    return validateDecoded(parseControlJsonText(decoder.decode(bytes)));
  } catch {
    return invalidRequest();
  }
}
