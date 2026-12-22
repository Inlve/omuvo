const MAX_ITEM_TEXT = 128_000;

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

export interface NativeItem {
  id: string;
  type: string;
  status?: string | null;
  content?: unknown[];
  text?: string;
  summary?: unknown[];
  command?: string;
  aggregatedOutput?: string;
  changes?: unknown[];
  server?: string;
  tool?: string;
  result?: unknown;
  error?: unknown;
  arguments?: unknown;
  contentItems?: unknown;
  query?: string;
}

export function nativeItem(value: unknown): NativeItem | undefined {
  if (!isRecord(value) || typeof value.id !== 'string' || typeof value.type !== 'string') return;
  const { id, type } = value;
  return {
    id,
    type,
    status: typeof value.status === 'string' ? value.status : null,
    content: Array.isArray(value.content) ? value.content : undefined,
    text: limitText(value.text),
    summary: Array.isArray(value.summary) ? value.summary : undefined,
    command: typeof value.command === 'string' ? value.command : undefined,
    aggregatedOutput: limitText(value.aggregatedOutput),
    changes: Array.isArray(value.changes) ? value.changes : undefined,
    server: typeof value.server === 'string' ? value.server : undefined,
    tool: typeof value.tool === 'string' ? value.tool : undefined,
    result: value.result,
    error: value.error,
    arguments: value.arguments,
    contentItems: value.contentItems,
    query: limitText(value.query),
  };
}

export function nativeTurn(value: unknown): NativeTurn | undefined {
  if (!isRecord(value) || typeof value.id !== 'string') return;
  return {
    id: value.id,
    items: Array.isArray(value.items)
      ? value.items.map(nativeItem).filter((item) => item !== undefined)
      : undefined,
    error: isRecord(value.error) ? { message: limitText(value.error.message) } : null,
  };
}

export function nativeThread(value: unknown): NativeThread | undefined {
  if (
    !isRecord(value) ||
    typeof value.id !== 'string' ||
    typeof value.cwd !== 'string' ||
    typeof value.updatedAt !== 'number' ||
    typeof value.createdAt !== 'number'
  )
    return;
  return {
    id: value.id,
    cwd: value.cwd,
    updatedAt: value.updatedAt,
    createdAt: value.createdAt,
    name: limitText(value.name),
    preview: limitText(value.preview),
    turns: Array.isArray(value.turns)
      ? value.turns.map(nativeTurn).filter((turn) => turn !== undefined)
      : undefined,
  };
}

export interface NativeTurn {
  id: string;
  items?: NativeItem[];
  error?: { message?: string } | null;
}

export interface NativeThread {
  id: string;
  cwd: string;
  updatedAt: number;
  createdAt: number;
  name?: string | null;
  preview?: string;
  turns?: NativeTurn[];
}

export interface TimelineItem {
  id: string;
  kind: 'user' | 'assistant' | 'reasoning' | 'plan' | 'tool';
  text: string;
  title?: string;
  status?: string | null;
}

export function limitText(value: unknown) {
  return typeof value === 'string' ? value.slice(0, MAX_ITEM_TEXT) : '';
}

function format(value: unknown) {
  return value == null ? '' : limitText(JSON.stringify(value, null, 2));
}

function tool(item: NativeItem, title: string | undefined, text: unknown): TimelineItem {
  return { kind: 'tool', id: item.id, title, text: limitText(text), status: item.status ?? null };
}

export function displayItem(item: NativeItem): TimelineItem {
  switch (item.type) {
    case 'userMessage':
      return {
        id: item.id,
        kind: 'user',
        text: limitText(
          (item.content ?? [])
            .map((part) =>
              isRecord(part) && part.type === 'text' ? limitText(part.text) : '[附件]',
            )
            .join('\n'),
        ),
      };
    case 'agentMessage':
      return { id: item.id, kind: 'assistant', text: limitText(item.text) };
    case 'reasoning':
      return { id: item.id, kind: 'reasoning', text: limitText(item.summary?.join('\n\n')) };
    case 'plan':
      return { id: item.id, kind: 'plan', text: limitText(item.text) };
    case 'commandExecution':
      return tool(item, item.command, item.aggregatedOutput);
    case 'fileChange':
      return tool(
        item,
        '文件变更',
        item.changes
          ?.filter(isRecord)
          .map((change) => [change.path, change.diff].filter(Boolean).join('\n'))
          .join('\n\n'),
      );
    case 'mcpToolCall':
      return tool(
        item,
        [item.server, item.tool].filter(Boolean).join(' / '),
        format(item.result ?? item.error ?? item.arguments),
      );
    case 'dynamicToolCall':
      return tool(item, item.tool, format(item.contentItems ?? item.arguments));
    case 'webSearch':
      return tool(item, '网页搜索', item.query);
    case 'imageView':
    case 'imageGeneration':
      return tool(item, '图片', '该事件包含图片。');
    case 'contextCompaction':
      return tool(item, '上下文压缩', '');
    default:
      return tool(item, item.type, '');
  }
}

export function displayThread(thread: NativeThread) {
  return {
    id: thread.id,
    title: limitText(thread.name || thread.preview).slice(0, 200) || '新会话',
    cwd: thread.cwd,
    updatedAt: thread.updatedAt,
    createdAt: thread.createdAt,
    agent: 'codex',
  };
}
