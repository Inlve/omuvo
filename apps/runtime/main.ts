import { startRuntime } from './server.ts';

const port = process.env.OMUVO_PORT ? Number(process.env.OMUVO_PORT) : 0;
if (!Number.isInteger(port) || port < 0 || port > 65535)
  throw new Error('OMUVO_PORT must be between 0 and 65535.');
const runtime = await startRuntime({ port });
console.log('omuvo: ' + runtime.url);

for (const signal of ['SIGINT', 'SIGTERM'] as const) {
  process.once(signal, () => {
    void runtime.close().catch(() => {
      process.exitCode = 1;
    });
  });
}
