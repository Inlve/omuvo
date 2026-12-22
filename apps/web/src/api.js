export async function request(path, { body, signal } = {}) {
  const reply = await fetch(`/api${path}`, {
    signal,
    ...(body === undefined ? {} : {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  });
  if (!reply.ok) {
    const details = await reply.json().catch(() => ({}));
    const error = new Error(details.error || `请求失败（${reply.status}）`);
    error.code = details.code;
    throw error;
  }
  return reply.json();
}

export function sessionPath(id, suffix = '') {
  return `/sessions/${encodeURIComponent(id)}${suffix}`;
}
