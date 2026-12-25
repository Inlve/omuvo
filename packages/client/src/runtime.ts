import {
  AGENT_PROFILE_STATUS_CAPABILITY,
  SESSION_ACTIVITY_CAPABILITY,
  SESSION_MODEL_CAPABILITY,
  type ActivityEvent,
  type AgentInspectResult,
  type AgentProfile,
  decodeControlText,
  MAX_CONTROL_MESSAGE_BYTES,
  type Capability,
  type Event as SessionEvent,
  type ErrorReason,
  type HelloResult,
  type InteractionRespondParams,
  type OperationReceipt,
  type ProfileStatus,
  type Request,
  type ResponseResult,
  type SessionActivity,
  type SessionCreateParams,
  type SessionHistoryResult,
  type SessionListParams,
  type SessionListResult,
  type SessionSnapshot,
  type SessionSubscribeResult,
  type TurnContinueAfterUnknownParams,
  type TurnStartImageParams,
  type TurnStartParams,
  type TurnStopParams,
  type WireError,
  type WorkbenchResult,
  type WorkbenchSaveParams,
} from '@omuvo/protocol/v1';

import { applyChanges, validSnapshot } from './session.ts';

export type {
  AgentInspectResult,
  Capability,
  Interaction,
  InteractionResponse,
  OperationReceipt,
  ProfileStatus,
  Question,
  SessionActivity,
  SessionHistoryResult,
  SessionSnapshot,
  SessionSummary,
  TimelineItem,
  TurnContinueAfterUnknownParams,
  TurnStartImageParams,
  Turn,
  WorkbenchResult,
  WorkbenchSaveParams,
  WorkbenchState,
} from '@omuvo/protocol/v1';

const capabilities: Capability[] = [
  'Agent.inspect',
  'Operation.get',
  'Session.list',
  'Session.create',
  'Session.subscribe',
  'Session.history',
  'Session.unsubscribe',
  'Turn.start',
  'Turn.continueAfterUnknown',
  'Turn.startImage',
  'Turn.stop',
  'Interaction.respond',
  'Workbench.read',
  'Workbench.save',
];
const requestedCapabilities = [
  ...capabilities,
  'Agent.profiles',
  AGENT_PROFILE_STATUS_CAPABILITY,
  SESSION_ACTIVITY_CAPABILITY,
  SESSION_MODEL_CAPABILITY,
];
const encoder = new TextEncoder();
const pendingLimit = 12;
const subscriptionLimit = 8;
const activityLimit = 256;

export class RequestError extends Error {
  readonly code: string;
  readonly reason?: ErrorReason;
  readonly operationId?: string;

  constructor(message: string, code: string, reason?: ErrorReason, operationId?: string) {
    super(message);
    this.name = 'RequestError';
    this.code = code;
    this.reason = reason;
    this.operationId = operationId;
  }
}

export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : '操作失败';
}

export type ConnectionState = Readonly<{
  status: 'connecting' | 'ready' | 'disconnected' | 'closed';
  capabilities: readonly Capability[];
  profiles?: readonly Readonly<AgentProfile>[];
  activity?: readonly Readonly<SessionActivity>[];
  profileStatus?: readonly Readonly<
    Omit<ProfileStatus, 'capabilities'> & {
      capabilities: readonly Capability[];
    }
  >[];
  error?: RequestError;
}>;

export type SubscriptionState = Readonly<{
  status: 'loading' | 'ready' | 'reconnecting' | 'error';
  snapshot?: SessionSnapshot;
  error?: RequestError;
}>;

type Socket = Pick<
  WebSocket,
  | 'readyState'
  | 'bufferedAmount'
  | 'send'
  | 'close'
  | 'onopen'
  | 'onclose'
  | 'onerror'
  | 'onmessage'
>;

export type RuntimeClientOptions = {
  createSocket?: () => Socket;
  requestTimeoutMs?: number;
  recoveryTimeoutMs?: number;
  retryDelayMs?: number;
  reconnectAttempts?: number;
};

type Timer = ReturnType<typeof setTimeout>;
type Uncorrelated<RequestType extends Request = Request> = RequestType extends Request
  ? Omit<RequestType, 'kind' | 'requestId'>
  : never;
type WriteRequest = Uncorrelated<Extract<Request, { operationId: string }>>;
type SubscriptionListener = (state: SubscriptionState) => void;
type Cursor = { epoch: string; seq: bigint; cursor: string };
type Pending = {
  resolve(result: ResponseResult): void;
  reject(error: RequestError): void;
  timer: Timer;
};
type Connection = {
  socket: Socket;
  pending: Map<string, Pending>;
  routes: Map<string, Subscription>;
  slots: Set<Subscription>;
  hello?: HelloResult;
  latestList?: symbol;
  openTimer?: Timer;
  readyAt?: number;
};
type Subscription = {
  sessionId: string;
  listeners: Set<SubscriptionListener>;
  state: SubscriptionState;
  position?: Cursor;
  nativeId?: string;
  attempted?: Connection;
};

function sameOriginSocket(): Socket {
  const endpoint = new URL('/v1', globalThis.location.href);
  endpoint.protocol = endpoint.protocol === 'https:' ? 'wss:' : 'ws:';
  return new WebSocket(endpoint);
}

function fault(code: string, message: string): RequestError {
  return new RequestError(message, code);
}

function connectionLost(): RequestError {
  return fault('connection_lost', '运行层连接已断开');
}

function invalidResponse(): RequestError {
  return fault('invalid_response', '运行层响应格式不正确');
}

function asRequestError(error: unknown): RequestError {
  return error instanceof RequestError ? error : invalidResponse();
}

function serverError(error: WireError): RequestError {
  return new RequestError(error.message ?? error.code, error.code, error.details?.reason);
}

function ensureResult<Result extends ResponseResult>(
  result: ResponseResult,
  check: (value: ResponseResult) => value is Result,
): Result {
  if (!check(result)) throw invalidResponse();
  return result;
}

function pause(duration: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    if (signal.aborted) {
      resolve();
      return;
    }
    const timer = setTimeout(finish, duration);
    signal.addEventListener('abort', finish, { once: true });
    function finish() {
      clearTimeout(timer);
      signal.removeEventListener('abort', finish);
      resolve();
    }
  });
}

function receiptFor(result: ResponseResult, operationId: string): OperationReceipt {
  if (!('operationId' in result) || result.operationId !== operationId) throw invalidResponse();
  return result;
}

export class RuntimeClient {
  private readonly subscribers = new Map<string, Subscription>();
  private readonly stateListeners = new Set<(state: ConnectionState) => void>();
  private currentState: ConnectionState = { status: 'closed', capabilities: [] };
  private connection?: Connection;
  private retryTimer?: Timer;
  private failures = 0;
  private lifecycle?: AbortController;
  private writes = 0;
  private readonly createSocket: () => Socket;
  private readonly requestTimeout: number;
  private readonly recoveryTimeout: number;
  private readonly retryDelay: number;
  private readonly reconnectAttempts: number;

  constructor(options: RuntimeClientOptions = {}) {
    this.createSocket = options.createSocket ?? sameOriginSocket;
    this.requestTimeout = options.requestTimeoutMs ?? 8_000;
    this.recoveryTimeout = options.recoveryTimeoutMs ?? 30_000;
    this.retryDelay = options.retryDelayMs ?? 250;
    this.reconnectAttempts = options.reconnectAttempts ?? 6;
  }

  get state(): ConnectionState {
    return this.currentState;
  }

  watchState(listener: (state: ConnectionState) => void): () => void {
    this.stateListeners.add(listener);
    listener(this.currentState);
    return () => this.stateListeners.delete(listener);
  }

  connect(): void {
    if (this.connection || this.retryTimer) return;
    this.lifecycle ??= new AbortController();
    this.failures = 0;
    this.open();
  }

  close(): void {
    this.lifecycle?.abort();
    this.lifecycle = undefined;
    clearTimeout(this.retryTimer);
    this.retryTimer = undefined;
    if (this.connection) this.disconnect(this.connection, connectionLost());
    this.subscribers.clear();
    this.publishState({ status: 'closed', capabilities: [] });
  }

  async list(params: SessionListParams = {}): Promise<SessionListResult> {
    const connection = this.connection;
    const list = Symbol();
    if (connection) connection.latestList = list;
    const result = await this.call({ method: 'Session.list', params });
    const page = ensureResult(result, (value): value is SessionListResult => 'sessions' in value);
    const hello = connection?.hello;
    if (hello?.profileStatus !== undefined) {
      if (
        !page.profileStatus ||
        page.profileStatus.some(({ capabilities }) =>
          capabilities.some((capability) => !hello.capabilities.includes(capability)),
        )
      ) {
        throw invalidResponse();
      }
      if (connection === this.connection && list === connection?.latestList) {
        const previous = params.cursor === undefined ? undefined : this.currentState.profileStatus;
        this.publishState({
          ...this.currentState,
          profileStatus: freezeProfileStatus(page.profileStatus, previous),
        });
      }
    }
    return page;
  }

  create(params: SessionCreateParams = {}): Promise<OperationReceipt> {
    return this.write({ method: 'Session.create', params, operationId: crypto.randomUUID() });
  }

  async inspect(profileId: string): Promise<AgentInspectResult> {
    const result = await this.call({ method: 'Agent.inspect', params: { profileId } });
    if (!('modelStatus' in result) || result.profileId !== profileId) {
      throw invalidResponse();
    }
    return result;
  }

  async history(sessionId: string, beforeItemId: string): Promise<SessionHistoryResult> {
    const result = await this.call({
      method: 'Session.history',
      params: { sessionId, beforeItemId },
    });
    if (
      !('timeline' in result) ||
      result.sessionId !== sessionId ||
      result.beforeItemId !== beforeItemId
    ) {
      throw invalidResponse();
    }
    return result;
  }

  startTurn(params: TurnStartParams): Promise<OperationReceipt> {
    return this.write({ method: 'Turn.start', params, operationId: crypto.randomUUID() });
  }

  continueAfterUnknown(params: TurnContinueAfterUnknownParams): Promise<OperationReceipt> {
    return this.write({
      method: 'Turn.continueAfterUnknown',
      params,
      operationId: crypto.randomUUID(),
    });
  }

  startImage(params: TurnStartImageParams): Promise<OperationReceipt> {
    return this.write({ method: 'Turn.startImage', params, operationId: crypto.randomUUID() });
  }

  stopTurn(params: TurnStopParams): Promise<OperationReceipt> {
    return this.write({ method: 'Turn.stop', params, operationId: crypto.randomUUID() });
  }

  respond(params: InteractionRespondParams): Promise<OperationReceipt> {
    return this.write({ method: 'Interaction.respond', params, operationId: crypto.randomUUID() });
  }

  async getOperation(operationId: string): Promise<OperationReceipt> {
    const result = await this.call({ method: 'Operation.get', params: { operationId } });
    return receiptFor(result, operationId);
  }

  async readWorkbench(): Promise<WorkbenchResult> {
    const result = await this.call({ method: 'Workbench.read', params: {} });
    return ensureResult(result, (value): value is WorkbenchResult => 'revision' in value);
  }

  async saveWorkbench(params: WorkbenchSaveParams): Promise<WorkbenchResult> {
    const result = ensureResult(
      await this.call({ method: 'Workbench.save', params }),
      (value): value is WorkbenchResult => 'revision' in value,
    );
    if (result.revision === params.expectedRevision) throw invalidResponse();
    return result;
  }

  subscribe(sessionId: string, listener: SubscriptionListener): () => void {
    let entry = this.subscribers.get(sessionId);
    if (!entry) {
      if (this.subscribers.size >= subscriptionLimit) {
        throw fault('resource_exhausted', '已达到会话订阅上限');
      }
      entry = { sessionId, listeners: new Set(), state: { status: 'loading' } };
      this.subscribers.set(sessionId, entry);
    }
    if (entry.listeners.size >= 32) {
      throw fault('resource_exhausted', '已达到会话监听上限');
    }
    const subscription = entry;
    const forward: SubscriptionListener = (state) => listener(state);
    subscription.listeners.add(forward);
    listener(subscription.state);
    if (this.connection?.hello) void this.attach(this.connection, subscription);
    return () => {
      if (!subscription.listeners.delete(forward) || subscription.listeners.size > 0) return;
      this.subscribers.delete(sessionId);
      const connection = this.connection;
      if (connection && subscription.nativeId) {
        void this.release(connection, subscription.nativeId, subscription);
      }
    };
  }

  private async write(request: WriteRequest): Promise<OperationReceipt> {
    const signal = this.lifecycle?.signal;
    if (!signal) throw connectionLost();
    if (this.writes >= 8) throw fault('resource_exhausted', '正在确认的操作过多');
    this.writes += 1;
    const operationId = request.operationId;
    try {
      let receipt: OperationReceipt | undefined;
      try {
        receipt = receiptFor(await this.call(request), operationId);
      } catch (error) {
        const failure = asRequestError(error);
        if (
          ![
            'connection_lost',
            'timeout',
            'invalid_response',
            'internal_error',
            'unavailable',
          ].includes(failure.code)
        )
          throw failure;
      }

      const deadline = Date.now() + this.recoveryTimeout;
      let pollDelay = this.retryDelay;
      while (!signal.aborted) {
        if (receipt) {
          if (
            'sessionId' in request.params &&
            receipt.details?.sessionId !== request.params.sessionId
          ) {
            break;
          }
          if ('turnId' in request.params && receipt.details?.turnId !== request.params.turnId) {
            break;
          }
          if (
            'interactionId' in request.params &&
            receipt.details?.interactionId !== request.params.interactionId
          ) {
            break;
          }
          if (!['accepted', 'inProgress'].includes(receipt.status)) return receipt;
        }
        const remaining =
          Math.min(deadline, receipt ? Date.parse(receipt.queryUntil) : Infinity) - Date.now();
        if (remaining <= 0) break;
        if (this.currentState.status === 'ready') {
          try {
            receipt = await this.getOperation(operationId);
          } catch (error) {
            if (
              ['forbidden', 'unauthenticated', 'operation_expired', 'unsupported_method'].includes(
                asRequestError(error).code,
              )
            )
              break;
          }
        }
        await pause(Math.min(pollDelay, remaining), signal);
        pollDelay = Math.min(pollDelay * 2, 2_000);
      }
      throw new RequestError(
        '无法确认操作结果，请查询原始操作回执',
        'outcome_unknown',
        undefined,
        operationId,
      );
    } finally {
      this.writes -= 1;
    }
  }

  private open(): void {
    if (!this.lifecycle) return;
    let socket: Socket;
    try {
      socket = this.createSocket();
    } catch {
      this.retry(connectionLost());
      return;
    }
    const connection: Connection = {
      socket,
      pending: new Map(),
      routes: new Map(),
      slots: new Set(),
    };
    this.connection = connection;
    connection.openTimer = setTimeout(
      () => this.disconnect(connection, connectionLost()),
      this.requestTimeout,
    );
    socket.onopen = () => void this.hello(connection);
    socket.onerror = () => this.disconnect(connection, connectionLost());
    socket.onclose = () => this.disconnect(connection, connectionLost());
    socket.onmessage = ({ data }: MessageEvent<unknown>) => this.receive(connection, data);
    this.publishState({ status: 'connecting', capabilities: [] });
  }

  private async hello(connection: Connection): Promise<void> {
    clearTimeout(connection.openTimer);
    try {
      const result = await this.request(connection, {
        method: 'Protocol.hello',
        params: { supportedVersions: ['1'], requestedCapabilities },
      });
      const hello = ensureResult(result, (value): value is HelloResult => 'capabilities' in value);
      if (
        hello.version !== '1' ||
        (hello.activity?.length ?? 0) > activityLimit ||
        hello.capabilities.some((capability) => !capabilities.includes(capability))
      ) {
        throw invalidResponse();
      }
      if (this.connection !== connection) return;
      connection.hello = hello;
      connection.readyAt = Date.now();
      this.publishState({
        status: 'ready',
        capabilities: Object.freeze([...hello.capabilities]),
        profiles:
          hello.profiles && Object.freeze(hello.profiles.map((profile) => Object.freeze(profile))),
        profileStatus: hello.profileStatus && freezeProfileStatus(hello.profileStatus),
        activity:
          hello.activity && Object.freeze(hello.activity.map((entry) => Object.freeze(entry))),
      });
      for (const entry of this.subscribers.values()) void this.attach(connection, entry);
    } catch (error) {
      const failure = asRequestError(error);
      const canRetry = !['incompatible_version', 'unauthenticated', 'forbidden'].includes(
        failure.code,
      );
      this.disconnect(connection, failure, canRetry);
    }
  }

  private receive(connection: Connection, data: unknown): void {
    if (connection !== this.connection) return;
    try {
      if (
        typeof data !== 'string' ||
        data.length > MAX_CONTROL_MESSAGE_BYTES ||
        !data.isWellFormed()
      ) {
        throw invalidResponse();
      }
      const message = decodeControlText(data);
      if (message.kind === 'event') {
        if (message.event === 'Session.activity') this.applyActivity(message);
        else this.applyEvent(connection, message);
      } else if (message.kind === 'response') {
        const pending = connection.pending.get(message.requestId);
        if (!pending) return;
        connection.pending.delete(message.requestId);
        clearTimeout(pending.timer);
        if ('error' in message) pending.reject(serverError(message.error));
        else pending.resolve(message.result);
      } else {
        throw invalidResponse();
      }
    } catch {
      this.disconnect(connection, invalidResponse());
    }
  }

  private async call(request: Uncorrelated): Promise<ResponseResult> {
    const connection = this.connection;
    if (!connection?.hello) throw fault('not_connected', '运行层尚未连接');
    if (
      request.method === 'Protocol.hello' ||
      !connection.hello.capabilities.includes(request.method)
    ) {
      throw fault('unsupported_method', '当前连接不支持此操作');
    }
    if (
      (request.method === 'Turn.start' || request.method === 'Turn.startImage') &&
      (request.params.model !== undefined || request.params.effort !== undefined) &&
      !connection.hello.capabilities.includes('Agent.inspect')
    ) {
      throw fault('unsupported_method', '当前连接不支持显式模型配置');
    }
    try {
      const result = await this.request(connection, request);
      if (connection !== this.connection) throw connectionLost();
      return result;
    } catch (error) {
      if (asRequestError(error).code === 'timeout') {
        this.disconnect(connection, connectionLost());
      }
      throw error;
    }
  }

  private async request(
    connection: Connection,
    request: Uncorrelated,
    onLateResult?: (result: ResponseResult) => void,
    onLateError?: () => void,
  ): Promise<ResponseResult> {
    if (connection !== this.connection || connection.socket.readyState !== 1) {
      throw fault('not_connected', '运行层尚未连接');
    }
    if (
      connection.pending.size >= pendingLimit ||
      connection.socket.bufferedAmount > MAX_CONTROL_MESSAGE_BYTES * pendingLimit
    ) {
      throw fault('client_backpressure', '运行层请求队列已满');
    }
    const requestId = crypto.randomUUID();
    const raw = JSON.stringify({ kind: 'request', requestId, ...request });
    const limit = connection.hello?.limits.maxControlMessageBytes ?? MAX_CONTROL_MESSAGE_BYTES;
    if (raw.length > limit || (raw.length * 3 > limit && encoder.encode(raw).byteLength > limit)) {
      throw fault('request_too_large', '请求超过运行层消息大小限制');
    }
    try {
      decodeControlText(raw);
    } catch {
      throw fault('invalid_request', '请求不符合运行层契约');
    }
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        if (onLateResult) {
          connection.pending.set(requestId, {
            resolve: onLateResult,
            reject: () => onLateError?.(),
            timer: setTimeout(
              () => this.disconnect(connection, connectionLost()),
              this.requestTimeout,
            ),
          });
        } else {
          connection.pending.delete(requestId);
        }
        reject(fault('timeout', '等待运行层响应超时'));
      }, this.requestTimeout);
      connection.pending.set(requestId, { resolve, reject, timer });
      try {
        connection.socket.send(raw);
      } catch {
        this.disconnect(connection, connectionLost());
      }
    });
  }

  private async attach(connection: Connection, entry: Subscription, fresh = false): Promise<void> {
    if (
      connection !== this.connection ||
      !connection.hello ||
      this.subscribers.get(entry.sessionId) !== entry ||
      (!fresh && connection.slots.size >= subscriptionLimit) ||
      (entry.attempted === connection && !fresh)
    )
      return;
    entry.attempted = connection;
    if (
      !connection.hello.capabilities.includes('Session.subscribe') ||
      !connection.hello.capabilities.includes('Session.unsubscribe')
    ) {
      this.publishSubscription(entry, {
        status: 'error',
        error: fault('unsupported_method', '当前连接不支持会话订阅'),
      });
      return;
    }
    connection.slots.add(entry);
    const previous = fresh ? undefined : entry.position;
    try {
      const reply = await this.request(
        connection,
        {
          method: 'Session.subscribe',
          params: { sessionId: entry.sessionId, ...(previous && { cursor: previous.cursor }) },
        },
        (late) => {
          if (!('view' in late) || connection.routes.has(late.subscriptionId)) {
            this.disconnect(connection, invalidResponse());
            return;
          }
          void this.release(connection, late.subscriptionId, entry);
        },
        () => this.freeSubscriptionSlot(connection, entry),
      );
      if (connection !== this.connection) return;
      const result = ensureResult(
        reply,
        (value): value is SessionSubscribeResult => 'view' in value,
      );
      if (connection.routes.has(result.subscriptionId)) throw invalidResponse();
      if (this.subscribers.get(entry.sessionId) !== entry) {
        await this.release(connection, result.subscriptionId, entry);
        return;
      }
      const next = { epoch: result.epoch, seq: BigInt(result.seq), cursor: result.cursor };
      let snapshot: SessionSnapshot | undefined;
      if (result.view.kind === 'resume') {
        if (!previous || previous.epoch !== next.epoch || previous.seq !== next.seq) {
          throw invalidResponse();
        }
        snapshot = entry.state.snapshot;
      } else {
        snapshot = result.view.snapshot;
      }
      if (!snapshot || !validSnapshot(snapshot, entry.sessionId)) throw invalidResponse();
      entry.position = next;
      entry.nativeId = result.subscriptionId;
      connection.routes.set(result.subscriptionId, entry);
      this.publishSubscription(entry, { status: 'ready', snapshot });
    } catch (error) {
      if (connection !== this.connection) return;
      const failure = asRequestError(error);
      if (failure.code === 'invalid_response') {
        this.disconnect(connection, failure);
        return;
      }
      if (this.subscribers.get(entry.sessionId) !== entry) {
        if (failure.code !== 'timeout') this.freeSubscriptionSlot(connection, entry);
        return;
      }
      if (failure.reason === 'invalid_cursor' && previous) {
        entry.position = undefined;
        await this.attach(connection, entry, true);
      } else if (failure.code === 'timeout') {
        this.disconnect(connection, failure);
      } else {
        entry.position = undefined;
        this.publishSubscription(entry, { status: 'error', error: failure });
        this.freeSubscriptionSlot(connection, entry);
      }
    }
  }

  private async release(
    connection: Connection,
    subscriptionId: string,
    entry: Subscription,
  ): Promise<void> {
    if (connection !== this.connection) return;
    connection.routes.delete(subscriptionId);
    try {
      const result = await this.request(connection, {
        method: 'Session.unsubscribe',
        params: { subscriptionId },
      });
      if (!('closed' in result) || result.subscriptionId !== subscriptionId)
        throw invalidResponse();
      this.freeSubscriptionSlot(connection, entry);
    } catch (error) {
      this.disconnect(connection, asRequestError(error));
    }
  }

  private freeSubscriptionSlot(connection: Connection, entry: Subscription): void {
    if (connection !== this.connection) return;
    connection.slots.delete(entry);
    for (const subscriber of this.subscribers.values()) void this.attach(connection, subscriber);
  }

  private applyEvent(connection: Connection, event: SessionEvent): void {
    const entry = connection.routes.get(event.subscriptionId);
    if (!entry) return;
    const previous = entry.position;
    const snapshot = entry.state.snapshot;
    if (
      !previous ||
      !snapshot ||
      event.epoch !== previous.epoch ||
      event.data.sessionId !== entry.sessionId
    )
      throw invalidResponse();
    const seq = BigInt(event.seq);
    if (seq < previous.seq || (seq === previous.seq && event.cursor === previous.cursor)) return;
    if (seq !== previous.seq + 1n || event.cursor === previous.cursor) throw invalidResponse();
    const next = applyChanges(snapshot, event.data.changes);
    if (!next) throw invalidResponse();
    entry.position = { epoch: event.epoch, seq, cursor: event.cursor };
    this.publishSubscription(entry, { status: 'ready', snapshot: next });
  }

  private disconnect(connection: Connection, error: RequestError, canRetry = true): void {
    if (this.connection !== connection) return;
    this.connection = undefined;
    clearTimeout(connection.openTimer);
    connection.socket.onopen =
      connection.socket.onclose =
      connection.socket.onerror =
      connection.socket.onmessage =
        null;
    connection.socket.close();
    for (const pending of connection.pending.values()) {
      clearTimeout(pending.timer);
      pending.reject(connectionLost());
    }
    connection.pending.clear();
    connection.routes.clear();
    connection.slots.clear();
    if (connection.readyAt && Date.now() - connection.readyAt > this.requestTimeout)
      this.failures = 0;
    for (const subscription of this.subscribers.values()) {
      subscription.nativeId = undefined;
      if (this.lifecycle) {
        this.publishSubscription(subscription, {
          status: 'reconnecting',
          snapshot: subscription.state.snapshot,
        });
      }
    }
    if (this.lifecycle) this.retry(error, canRetry);
  }

  private applyActivity({ data }: ActivityEvent): void {
    const current = this.currentState.activity;
    if (!current) throw invalidResponse();
    const index = current.findIndex(({ sessionId }) => sessionId === data.sessionId);
    if (data.turnId === undefined && index < 0) return;
    if (index < 0 && current.length >= activityLimit) throw invalidResponse();
    const activity = [...current];
    if (data.turnId === undefined) activity.splice(index, 1);
    else if (index < 0) activity.push(Object.freeze(data));
    else activity[index] = Object.freeze(data);
    this.publishState({ ...this.currentState, activity: Object.freeze(activity) });
  }

  private retry(error: RequestError, allowed = true): void {
    if (!this.lifecycle) return;
    if (allowed && this.failures < this.reconnectAttempts) {
      const delay = Math.min(this.retryDelay * 2 ** this.failures, 4_000);
      this.failures += 1;
      this.retryTimer = setTimeout(() => {
        this.retryTimer = undefined;
        this.open();
      }, delay);
    } else {
      const revoked = ['unauthenticated', 'forbidden'].includes(error.code);
      for (const subscription of this.subscribers.values()) {
        if (revoked) subscription.position = undefined;
        this.publishSubscription(subscription, {
          status: 'error',
          snapshot: revoked ? undefined : subscription.state.snapshot,
          error,
        });
      }
    }
    this.publishState({ status: 'disconnected', capabilities: [], error });
  }

  private publishState(state: ConnectionState): void {
    this.currentState = Object.freeze(state);
    for (const listener of this.stateListeners) listener(this.currentState);
  }

  private publishSubscription(entry: Subscription, state: SubscriptionState): void {
    entry.state = Object.freeze(state);
    for (const listener of entry.listeners) listener(entry.state);
  }
}

function freezeProfileStatus(
  profiles: ProfileStatus[],
  previous?: ConnectionState['profileStatus'],
): ConnectionState['profileStatus'] {
  const incomplete = new Set(
    previous
      ?.filter(({ historyUnavailable }) => historyUnavailable)
      .map(({ profileId }) => profileId),
  );
  return Object.freeze(
    profiles.map((profile) =>
      Object.freeze({
        ...profile,
        capabilities: Object.freeze([...profile.capabilities]),
        historyUnavailable: profile.historyUnavailable || incomplete.has(profile.profileId),
      }),
    ),
  );
}
