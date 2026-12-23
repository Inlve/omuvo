import { app, clipboard, dialog } from 'electron';
import { appendFileSync } from 'node:fs';
import { isAbsolute, join } from 'node:path';

app.commandLine.appendSwitch('remote-debugging-address', '127.0.0.1');
app.commandLine.appendSwitch('remote-debugging-port', '0');
app.commandLine.appendSwitch('use-mock-keychain');
app.commandLine.appendSwitch('proxy-server', 'http://127.0.0.1:1');
app.commandLine.appendSwitch('host-resolver-rules', 'MAP * ~NOTFOUND, EXCLUDE 127.0.0.1');

const saveDirectory = process.env.OMUVO_TEST_SAVE_DIRECTORY;
clipboard.writeText = (text) => {
  if (!saveDirectory || !isAbsolute(saveDirectory)) throw new Error('Missing fixture directory');
  appendFileSync(join(saveDirectory, 'clipboard.jsonl'), JSON.stringify(text) + '\n', {
    mode: 0o600,
  });
};
dialog.showSaveDialog = async () =>
  saveDirectory && isAbsolute(saveDirectory)
    ? { canceled: false, filePath: join(saveDirectory, 'saved-code.txt') }
    : { canceled: true };

await import('../../apps/desktop/dist/main.js');
