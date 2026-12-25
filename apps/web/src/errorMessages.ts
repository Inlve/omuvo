import { RequestError } from '@omuvo/client';
import type { ErrorReason } from '@omuvo/protocol/v1';
import { workbenchLabels as labels } from './workbenchLabels.ts';

export const conflictMessages: Partial<Record<ErrorReason, string>> = {
  agent_unavailable: labels.agentUnavailable,
  agent_capability_unavailable: labels.agentUnavailable,
  stale_revision: '会话已在另一端更新。请核对最新状态后再发送，草稿已保留。',
  session_busy: '会话正在执行任务。任务结束后可以继续发送，草稿已保留。',
  native_session_occupied: '会话正在被其他客户端使用，草稿已保留。',
  stale_turn: '当前轮次已经变化。',
  interaction_closed: '这项交互已经处理。',
  interaction_expired: '这项交互已过期。',
};

export const continuationConflicts: Partial<Record<ErrorReason, string>> = {
  stale_revision: labels.continueUnknownHistoryChanged,
  stale_turn: labels.continueUnknownTurnChanged,
  session_busy: labels.continueUnknownBusy,
};

export function describeError(error: unknown, continuation = false) {
  if (error instanceof RequestError && error.reason) {
    return (
      (continuation ? continuationConflicts[error.reason] : undefined) ??
      conflictMessages[error.reason] ??
      error.message
    );
  }
  return error instanceof Error ? error.message : '操作失败';
}
