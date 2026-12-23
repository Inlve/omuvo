import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import {
  ArrowUp,
  BookOpen,
  Folder,
  Paperclip,
  SlidersHorizontal,
  Square,
  Terminal,
  X,
} from 'lucide-react';
import type { AgentProfile } from '@omuvo/protocol/v1';
import type { Attachment, SendShortcut } from './composerDraft';
import { workbenchLabels as labels } from './workbenchLabels';

interface ComposerProps {
  agentName: string;
  agentSelection?: {
    selectedId: string;
    options: readonly Readonly<AgentProfile & { disabled: boolean }>[];
    disabled: boolean;
    onSelect: (id: string) => void;
  };
  value: string;
  hasPayload: boolean;
  onChange: (text: string) => void;
  onSend: () => void;
  onStop: () => void;
  canSend: boolean;
  canStop: boolean;
  busy: boolean;
  running: boolean;
  shortcut: SendShortcut;
  attachments: readonly Attachment[];
  attachmentError?: string;
  importing: boolean;
  allowImage: boolean;
  onImport: (files: File[], selection: 'files' | 'directory') => void;
  onClearAttachmentError: () => void;
  onRemove: (id: string) => void;
  queued: boolean;
  canQueue: boolean;
  canRestore: boolean;
  onQueue: () => void;
  onRestore: () => void;
  onDiscard: () => void;
  editing: boolean;
  onEndEdit: () => void;
  onAgentControls: () => void;
  nativeCommands?: readonly string[];
  agentControls?: ReactNode;
  modelLabel?: string;
  focusVersion: number;
  projectName: string;
  onMemory: () => void;
  memoryAttached: boolean;
}

export function Composer({
  agentName,
  agentSelection,
  value,
  hasPayload,
  onChange,
  onSend,
  onStop,
  canSend,
  canStop,
  busy,
  running,
  shortcut,
  attachments,
  attachmentError,
  importing,
  allowImage,
  onImport,
  onClearAttachmentError,
  onRemove,
  queued,
  canQueue,
  canRestore,
  onQueue,
  onRestore,
  onDiscard,
  editing,
  onEndEdit,
  onAgentControls,
  nativeCommands,
  agentControls,
  modelLabel,
  focusVersion,
  projectName,
  onMemory,
  memoryAttached,
}: ComposerProps) {
  const field = useRef<HTMLTextAreaElement>(null);
  const filePicker = useRef<HTMLInputElement>(null);
  const directoryPicker = useRef<HTMLInputElement>(null);
  const [referencesOpen, setReferencesOpen] = useState(false);
  const [actionsOpen, setActionsOpen] = useState(false);
  const composing = useRef(false);

  useLayoutEffect(() => {
    const node = field.current;
    if (!node) return;
    node.style.height = 'auto';
    node.style.height = node.scrollHeight + 'px';
  }, [value]);

  useEffect(() => {
    directoryPicker.current?.setAttribute('webkitdirectory', '');
  }, []);

  useEffect(() => {
    if (focusVersion > 0) field.current?.focus();
  }, [focusVersion]);

  function submit(event: { preventDefault(): void }) {
    event.preventDefault();
    if (!canSend || !hasPayload || running || busy || importing || attachmentError) return;
    onSend();
  }

  return (
    <form
      className="composer"
      onSubmit={submit}
      onDragOver={(event) => {
        if (event.dataTransfer.types.includes('Files')) event.preventDefault();
      }}
      onDrop={(event) => {
        const files = Array.from(event.dataTransfer.files);
        if (!files.length && !event.dataTransfer.types.includes('Files')) return;
        event.preventDefault();
        if (!importing && !busy && files.length) onImport(files, 'files');
      }}
    >
      {agentControls}
      {editing && (
        <div className="composer-secondary">
          {labels.editingMessage}
          <button type="button" className="workbench-button" onClick={onEndEdit}>
            {labels.close}
          </button>
        </div>
      )}
      {attachments.map((attachment) => (
        <div key={attachment.id} className="composer-attachment">
          <details>
            <summary>{attachment.name}</summary>
            {attachment.kind === 'image' ? (
              <img src={'data:image/png;base64,' + attachment.pngBase64} alt={attachment.name} />
            ) : (
              <pre>{attachment.content}</pre>
            )}
          </details>
          {attachment.kind === 'image' && (
            <small>
              {attachment.scaled && labels.scaledImage + ' '}
              {labels.imageDisclosure}
            </small>
          )}
          <button
            type="button"
            className="icon-button"
            aria-label={labels.removeAttachment + ' ' + attachment.name}
            onClick={() => onRemove(attachment.id)}
          >
            <X size={15} />
          </button>
        </div>
      ))}
      {(attachmentError || importing) && (
        <div className="composer-secondary" role={attachmentError ? 'alert' : 'status'}>
          {attachmentError ?? labels.readingAttachment}
          {attachmentError && (
            <button type="button" className="workbench-button" onClick={onClearAttachmentError}>
              {labels.close}
            </button>
          )}
        </div>
      )}
      {queued && (
        <div className="composer-secondary">
          {labels.queuedDraft}
          <button
            type="button"
            className="workbench-button"
            disabled={!canRestore}
            onClick={onRestore}
          >
            {labels.restoreDraft}
          </button>
          <button type="button" className="workbench-button" onClick={onDiscard}>
            {labels.discardDraft}
          </button>
        </div>
      )}
      <textarea
        ref={field}
        aria-label="消息"
        placeholder="输入消息，或描述你的任务…"
        rows={2}
        value={value}
        onChange={(event) => {
          const text = event.target.value;
          onChange(text);
          if (!text.startsWith('/')) setActionsOpen(false);
        }}
        onCompositionStart={() => {
          composing.current = true;
        }}
        onCompositionEnd={() => {
          composing.current = false;
        }}
        onPaste={(event) => {
          const files = Array.from(event.clipboardData.files);
          if (!files.length) return;
          event.preventDefault();
          if (!busy && !importing) onImport(files, 'files');
        }}
        onKeyDown={(event) => {
          if (composing.current || event.nativeEvent.isComposing || event.keyCode === 229) return;
          if (event.key === '/' && !value && !event.ctrlKey && !event.metaKey && !event.altKey) {
            setActionsOpen(true);
          }
          if (actionsOpen && event.key === 'Enter' && value === '/') {
            event.preventDefault();
            return;
          }
          if (actionsOpen && event.key === 'Escape') {
            event.preventDefault();
            setActionsOpen(false);
            return;
          }
          if (event.key === '@' && !event.ctrlKey && !event.metaKey && !event.altKey) {
            setReferencesOpen(true);
          }
          if (
            event.key === 'Enter' &&
            !running &&
            !event.shiftKey &&
            !event.altKey &&
            (shortcut === 'enter'
              ? !event.metaKey && !event.ctrlKey
              : event.metaKey || event.ctrlKey)
          ) {
            submit(event);
          }
        }}
      />
      {actionsOpen && (
        <section className="agent-controls" aria-label={labels.slashActions}>
          <div className="composer-secondary">
            <strong>{labels.localActions}</strong>
            <button type="button" className="workbench-button" onClick={onAgentControls}>
              {labels.inspectAgent}
            </button>
            <button
              type="button"
              className="workbench-button"
              onClick={() => {
                setActionsOpen(false);
                setReferencesOpen(true);
              }}
            >
              {labels.addAttachment}
            </button>
            <button
              type="button"
              className="workbench-button"
              onClick={() => setActionsOpen(false)}
            >
              {labels.close}
            </button>
          </div>
          {nativeCommands && (
            <div className="composer-secondary">
              <strong>{labels.nativeCommands}</strong>
              {nativeCommands.length ? (
                nativeCommands.map((command) => (
                  <code key={command}>{command.startsWith('/') ? command : '/' + command}</code>
                ))
              ) : (
                <span>{labels.nativeCommandsEmpty}</span>
              )}
            </div>
          )}
        </section>
      )}
      <input
        ref={filePicker}
        type="file"
        aria-label={labels.selectFiles}
        accept={allowImage ? undefined : 'text/*,.md,.rs,.ts,.json,.toml,.py'}
        multiple
        disabled={busy || importing}
        hidden
        onChange={(event) => {
          const files = Array.from(event.currentTarget.files ?? []);
          event.currentTarget.value = '';
          if (files.length) onImport(files, 'files');
        }}
      />
      <input
        ref={directoryPicker}
        type="file"
        aria-label={labels.selectDirectory}
        multiple
        disabled={busy || importing}
        hidden
        onChange={(event) => {
          const files = Array.from(event.currentTarget.files ?? []);
          event.currentTarget.value = '';
          if (files.length) onImport(files, 'directory');
        }}
      />
      {referencesOpen && (
        <div className="composer-secondary">
          <button
            type="button"
            className="workbench-button"
            disabled={busy || importing}
            onClick={() => {
              setReferencesOpen(false);
              filePicker.current?.click();
            }}
          >
            {labels.selectFiles}
          </button>
          <button
            type="button"
            className="workbench-button"
            disabled={busy || importing}
            onClick={() => {
              setReferencesOpen(false);
              directoryPicker.current?.click();
            }}
          >
            {labels.selectDirectory}
          </button>
          <button
            type="button"
            className="workbench-button"
            onClick={() => setReferencesOpen(false)}
          >
            {labels.close}
          </button>
        </div>
      )}
      <div className="composer-footer">
        <div className="composer-context">
          <span className="provider">
            <Terminal size={15} aria-hidden="true" />
            {agentSelection ? (
              <select
                className="agent-select"
                aria-label={labels.selectAgent}
                value={agentSelection.selectedId}
                disabled={agentSelection.disabled}
                onChange={(event) => agentSelection.onSelect(event.target.value)}
              >
                {!agentSelection.options.some(
                  ({ profileId }) => profileId === agentSelection.selectedId,
                ) && (
                  <option value={agentSelection.selectedId} disabled>
                    {agentName}
                  </option>
                )}
                {agentSelection.options.map(({ profileId, label, disabled }) => (
                  <option key={profileId} value={profileId} disabled={disabled}>
                    {label}
                  </option>
                ))}
              </select>
            ) : (
              agentName
            )}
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
            className="workbench-button composer-agent-controls"
            aria-label={labels.agentControls}
            aria-expanded={Boolean(agentControls)}
            onClick={onAgentControls}
          >
            <SlidersHorizontal size={15} /> {modelLabel}
          </button>
          {running && (
            <button
              type="button"
              className="workbench-button"
              disabled={!canQueue}
              onClick={onQueue}
            >
              {labels.queueDraft}
            </button>
          )}
          <button
            type="button"
            className="icon-button"
            aria-label={labels.addAttachment}
            title={labels.addAttachment}
            aria-expanded={referencesOpen}
            onClick={() => setReferencesOpen((open) => !open)}
          >
            <Paperclip size={16} />
          </button>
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
              disabled={!hasPayload || !canSend || busy || importing || Boolean(attachmentError)}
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
