import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import {
  ArrowUp,
  BookOpen,
  Folder,
  Plus,
  SlidersHorizontal,
  Square,
  Monitor,
  X,
} from 'lucide-react';
import { Button, IconButton, Select } from '@omuvo/ui';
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
  effort?: string;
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
  effort,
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
    <>
      <form
        aria-label={labels.composerName}
        className="min-h-(--composer-min-height) rounded-lg border border-solid border-default bg-input px-2.5 py-2 focus-within:border-focus"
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
          <div className="my-1 flex flex-wrap items-center gap-1.5 text-xs text-secondary">
            {labels.editingMessage}
            <Button type="button" className="text-xs" onClick={onEndEdit}>
              {labels.close}
            </Button>
          </div>
        )}
        {attachments.map((attachment) => (
          <div
            key={attachment.id}
            className="my-1 flex flex-wrap items-center gap-1.5 text-xs text-secondary"
            data-composer-attachment=""
          >
            <details className="min-w-0 max-w-full wrap-anywhere">
              <summary>{attachment.name}</summary>
              {attachment.kind === 'image' ? (
                <img
                  className="max-h-40 max-w-full"
                  src={'data:image/png;base64,' + attachment.pngBase64}
                  alt={attachment.name}
                />
              ) : (
                <pre className="max-h-40 overflow-auto whitespace-pre-wrap">
                  {attachment.content}
                </pre>
              )}
            </details>
            {attachment.kind === 'image' && (
              <small>
                {attachment.scaled && labels.scaledImage + ' '}
                {labels.imageDisclosure}
              </small>
            )}
            <IconButton
              type="button"
              className="shrink-0 bg-transparent text-secondary"
              aria-label={labels.removeAttachment + ' ' + attachment.name}
              onClick={() => onRemove(attachment.id)}
            >
              <X size={15} />
            </IconButton>
          </div>
        ))}
        {(attachmentError || importing) && (
          <div
            className="my-1 flex flex-wrap items-center gap-1.5 text-xs text-secondary"
            role={attachmentError ? 'alert' : 'status'}
          >
            {attachmentError ?? labels.readingAttachment}
            {attachmentError && (
              <Button type="button" className="text-xs" onClick={onClearAttachmentError}>
                {labels.close}
              </Button>
            )}
          </div>
        )}
        {queued && (
          <div className="my-1 flex flex-wrap items-center gap-1.5 text-xs text-secondary">
            {labels.queuedDraft}
            <Button type="button" className="text-xs" disabled={!canRestore} onClick={onRestore}>
              {labels.restoreDraft}
            </Button>
            <Button type="button" className="text-xs" onClick={onDiscard}>
              {labels.discardDraft}
            </Button>
          </div>
        )}
        <textarea
          className="block min-h-11 max-h-[min(170px,25vh)] w-full resize-none border-none bg-transparent px-0.5 py-0 text-sm leading-[1.55] outline-none! placeholder:text-secondary group-data-empty/body:min-h-20"
          ref={field}
          aria-label={labels.draftName}
          placeholder={labels.messagePlaceholder}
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
          <section
            className="max-h-52 overflow-auto rounded-lg bg-canvas p-2 text-xs"
            aria-label={labels.slashActions}
          >
            <div className="my-1 flex flex-wrap items-center gap-1.5 text-xs text-secondary">
              <strong>{labels.localActions}</strong>
              <Button type="button" className="text-xs" onClick={onAgentControls}>
                {labels.inspectAgent}
              </Button>
              <Button
                type="button"
                className="text-xs"
                onClick={() => {
                  setActionsOpen(false);
                  setReferencesOpen(true);
                }}
              >
                {labels.addAttachment}
              </Button>
              <Button type="button" className="text-xs" onClick={() => setActionsOpen(false)}>
                {labels.close}
              </Button>
            </div>
            {nativeCommands && (
              <div className="my-1 flex flex-wrap items-center gap-1.5 text-xs text-secondary">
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
          <div className="my-1 flex flex-wrap items-center gap-1.5 text-xs text-secondary">
            <Button
              type="button"
              className="text-xs"
              disabled={busy || importing}
              onClick={() => {
                setReferencesOpen(false);
                filePicker.current?.click();
              }}
            >
              {labels.selectFiles}
            </Button>
            <Button
              type="button"
              className="text-xs"
              disabled={busy || importing}
              onClick={() => {
                setReferencesOpen(false);
                directoryPicker.current?.click();
              }}
            >
              {labels.selectDirectory}
            </Button>
            <Button type="button" className="text-xs" onClick={() => setReferencesOpen(false)}>
              {labels.close}
            </Button>
          </div>
        )}
        <div className="flex min-w-0 items-center justify-between gap-1.5">
          <div className="flex min-w-0 flex-wrap items-center gap-1.5 max-[481px]:gap-0.5">
            <IconButton
              type="button"
              className="shrink-0 bg-transparent text-secondary"
              aria-label={labels.addAttachment}
              title={labels.addAttachment}
              aria-expanded={referencesOpen}
              onClick={() => setReferencesOpen((open) => !open)}
            >
              <Plus size={16} />
            </IconButton>
            <Button
              type="button"
              className="bg-transparent text-xs text-secondary data-[attached=true]:bg-selected data-[attached=true]:text-primary"
              data-memory-control=""
              aria-haspopup="dialog"
              data-attached={memoryAttached}
              onClick={onMemory}
            >
              <BookOpen size={14} /> {memoryAttached ? labels.memoryAttached : labels.memory}
            </Button>
            {projectName && (
              <span
                className="flex min-w-0 items-center gap-1 text-xs text-secondary max-[481px]:max-w-22"
                title={labels.localDirectory}
              >
                <Folder size={14} /> <span className="truncate">{projectName}</span>
              </span>
            )}
          </div>
          <div className="flex shrink-0 items-center justify-end gap-1.5 max-[481px]:gap-0.5">
            {running && (
              <Button type="button" className="text-xs" disabled={!canQueue} onClick={onQueue}>
                {labels.queueDraft}
              </Button>
            )}
            {running ? (
              <Button
                type="button"
                className="size-[26px] min-h-0 flex-none rounded-full bg-btn-contrast-bg p-0 text-btn-contrast-fg enabled:hover:bg-secondary disabled:bg-active disabled:text-secondary"
                disabled={busy || !canStop}
                onClick={onStop}
                title={labels.stopGeneration}
                aria-label={labels.stopGeneration}
              >
                <Square size={14} fill="currentColor" />
              </Button>
            ) : (
              <Button
                type="submit"
                className="size-[26px] min-h-0 flex-none rounded-full bg-btn-contrast-bg p-0 text-btn-contrast-fg enabled:hover:bg-secondary disabled:bg-active disabled:text-secondary"
                disabled={!hasPayload || !canSend || busy || importing || Boolean(attachmentError)}
                title={labels.sendMessage}
                aria-label={labels.sendMessage}
              >
                <ArrowUp size={16} />
              </Button>
            )}
          </div>
        </div>
      </form>
      <div
        className="-mt-1.5 flex h-(--composer-sessionbar-height) min-w-0 items-center justify-between gap-1.5 font-code text-[11px] leading-none whitespace-nowrap text-secondary tabular-nums"
        role="group"
        aria-label={labels.sessionInfo}
      >
        <div className="session-options flex min-w-0 items-center gap-1.5 overflow-x-auto px-0.5 [scrollbar-width:none] *:flex-none max-[481px]:gap-0.5">
          <Monitor size={13} aria-hidden="true" /> {labels.localHost} ·
          <span data-session-agent-name={agentSelection?.selectedId ?? ''}>
            {agentSelection ? (
              <Select
                aria-label={labels.selectAgent}
                value={agentSelection.selectedId}
                disabled={agentSelection.disabled}
                onValueChange={agentSelection.onSelect}
                options={[
                  ...(!agentSelection.options.some(
                    ({ profileId }) => profileId === agentSelection.selectedId,
                  )
                    ? [{ value: agentSelection.selectedId, label: agentName, disabled: true }]
                    : []),
                  ...agentSelection.options.map(({ profileId, label, disabled }) => ({
                    value: profileId,
                    label,
                    disabled,
                  })),
                ]}
              />
            ) : (
              agentName
            )}
          </span>
          ·
          <Button
            type="button"
            aria-label={labels.agentControls}
            title={modelLabel ?? labels.defaultModel}
            aria-expanded={Boolean(agentControls)}
            onClick={onAgentControls}
          >
            <SlidersHorizontal size={13} />{' '}
            <span>{modelLabel ?? labels.selectedModel + ': ' + labels.nativeDefault}</span> ·{' '}
            {labels.shortEffort}: {effort ?? labels.nativeDefault}
          </Button>
        </div>
        <span
          className="flex flex-none items-center gap-1"
          role="img"
          aria-label={labels.contextUnknown}
          title={labels.contextUnknown}
        >
          <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true">
            <circle cx="7" cy="7" r="6" stroke="currentColor" strokeDasharray="2 2" fill="none" />
          </svg>{' '}
          —
        </span>
      </div>
    </>
  );
}
