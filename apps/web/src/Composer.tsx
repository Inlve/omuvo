import { useEffect, useRef } from 'react';
import { ArrowUp, BookOpen, Folder, Square, Terminal } from 'lucide-react';
import { agentName } from './agent';
import { workbenchLabels as labels } from './workbenchLabels';

interface ComposerProps {
  value: string;
  onChange: (text: string) => void;
  onSend: () => void;
  onStop: () => void;
  canSend: boolean;
  canStop: boolean;
  busy: boolean;
  running: boolean;
  focusVersion: number;
  projectName: string;
  onMemory: () => void;
  memoryAttached: boolean;
}

export function Composer({
  value,
  onChange,
  onSend,
  onStop,
  canSend,
  canStop,
  busy,
  running,
  focusVersion,
  projectName,
  onMemory,
  memoryAttached,
}: ComposerProps) {
  const field = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    if (focusVersion > 0) field.current?.focus();
  }, [focusVersion]);

  function submit(event: { preventDefault(): void }) {
    event.preventDefault();
    if (!canSend || !value.trim() || running || busy) return;
    onSend();
  }

  return (
    <form className="composer" onSubmit={submit}>
      <textarea
        ref={field}
        aria-label="消息"
        placeholder="输入消息，或描述你的任务…"
        rows={2}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        onKeyDown={(event) => {
          if (
            event.key === 'Enter' &&
            !event.shiftKey &&
            !event.nativeEvent.isComposing &&
            event.keyCode !== 229
          ) {
            submit(event);
          }
        }}
      />
      <div className="composer-footer">
        <div className="composer-context">
          <span className="provider">
            <Terminal size={15} /> {agentName}
          </span>
          {projectName && (
            <span className="composer-directory" title={labels.localDirectory}>
              <Folder size={14} /> <span>{projectName}</span>
            </span>
          )}
        </div>
        <div className="composer-actions">
          <button
            type="button"
            className="workbench-button composer-memory"
            aria-haspopup="dialog"
            data-attached={memoryAttached}
            onClick={onMemory}
          >
            <BookOpen size={14} /> {memoryAttached ? labels.memoryAttached : labels.memory}
          </button>
          {running ? (
            <button
              type="button"
              className="send-button"
              disabled={busy || !canStop}
              onClick={onStop}
              title="停止生成"
              aria-label="停止生成"
            >
              <Square size={14} fill="currentColor" />
            </button>
          ) : (
            <button
              type="submit"
              className="send-button"
              disabled={!value.trim() || !canSend || busy}
              title="发送消息"
              aria-label="发送消息"
            >
              <ArrowUp size={20} />
            </button>
          )}
        </div>
      </div>
    </form>
  );
}
