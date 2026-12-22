const MAX_ITEM_TEXT = 128_000;

export function limitText(value) {
  return typeof value === 'string' ? value.slice(0, MAX_ITEM_TEXT) : '';
}

function format(value) {
  return value == null ? '' : limitText(JSON.stringify(value, null, 2));
}

function tool(item, title, text) {
  return { kind: 'tool', id: item.id, title, text: limitText(text), status: item.status ?? null };
}

export function displayItem(item) {
  switch (item.type) {
    case 'userMessage':
      return { id: item.id, kind: 'user', text: limitText(item.content
        .map(part => part.type === 'text' ? part.text : '[附件]')
        .join('\n')) };
    case 'agentMessage':
      return { id: item.id, kind: 'assistant', text: limitText(item.text) };
    case 'reasoning':
      return { id: item.id, kind: 'reasoning', text: limitText(item.summary?.join('\n\n')) };
    case 'plan':
      return { id: item.id, kind: 'plan', text: limitText(item.text) };
    case 'commandExecution':
      return tool(item, item.command, item.aggregatedOutput);
    case 'fileChange':
      return tool(item, '文件变更', item.changes?.map(change => [change.path, change.diff].filter(Boolean).join('\n')).join('\n\n'));
    case 'mcpToolCall':
      return tool(item, [item.server, item.tool].filter(Boolean).join(' / '), format(item.result ?? item.error ?? item.arguments));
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

export function displayThread(thread) {
  return {
    id: thread.id,
    title: limitText(thread.name || thread.preview).slice(0, 200) || '新会话',
    cwd: thread.cwd,
    updatedAt: thread.updatedAt,
    createdAt: thread.createdAt,
    agent: 'codex',
  };
}
