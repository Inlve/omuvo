import { useState } from 'react';
import { OrganizationDialog } from './OrganizationDialog';
import type { MemoryNote, Organization } from './organization';
import './sidebar.css';

function Note({ note, children }: { note: MemoryNote; children?: React.ReactNode }) {
  return (
    <details className="workspace-memory-note">
      <summary>{note.title}</summary>
      <small className="organization-muted">来源 · {note.source}</small>
      <p>{note.text}</p>
      {children}
    </details>
  );
}

function MemoryContents({ organization }: { organization: Organization }) {
  const [editing, setEditing] = useState(false);
  const [title, setTitle] = useState('');
  const [text, setText] = useState('');

  if (!organization.workspaceName) {
    return <p>将会话归入工作区后，可以查看和保存该工作区的记忆。</p>;
  }
  return (
    <>
      <p className="organization-muted">
        记忆保存在此窗口内，刷新后清空。附加的文字会随下一条消息发给
        Agent，也可能进入模型请求和会话历史。
      </p>
      {organization.notes.length === 0 && <p>此工作区还没有记忆。</p>}
      {organization.notes.map((note) => {
        const attached = organization.selectedNote?.id === note.id;
        return (
          <Note key={note.id} note={note}>
            <button
              type="button"
              aria-pressed={attached}
              onClick={() => {
                if (attached) organization.clearAttachment();
                else {
                  organization.attach(note);
                  organization.closeMemory();
                }
              }}
            >
              {attached ? '取消附加' : '附加到这轮'}
            </button>
          </Note>
        );
      })}
      {organization.archive && (
        <details className="workspace-memory-note">
          <summary>{organization.archive.name} · 原工作区归档</summary>
          <p className="organization-muted">只读资料，保留原工作区的共享范围。</p>
          {organization.archive.notes.map((note) => (
            <Note key={note.id} note={note} />
          ))}
        </details>
      )}
      {editing ? (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            if (!title.trim() || !text.trim()) return;
            organization.saveNote(title.trim(), text.trim(), organization.path);
            setEditing(false);
            setTitle('');
            setText('');
          }}
        >
          <label>
            标题
            <input
              maxLength={60}
              required
              value={title}
              onChange={(event) => setTitle(event.target.value)}
            />
          </label>
          <label>
            内容
            <textarea
              maxLength={1000}
              required
              rows={4}
              value={text}
              onChange={(event) => setText(event.target.value)}
            />
          </label>
          <footer>
            <button type="button" onClick={() => setEditing(false)}>
              取消
            </button>
            <button
              type="submit"
              className="organization-primary"
              disabled={!title.trim() || !text.trim()}
            >
              保存到此工作区
            </button>
          </footer>
        </form>
      ) : (
        <button type="button" onClick={() => setEditing(true)}>
          新建记忆
        </button>
      )}
    </>
  );
}

export function MemoryDialog({ organization }: { organization: Organization }) {
  if (!organization.memoryOpen) return null;
  return (
    <OrganizationDialog
      title={organization.workspaceName ? `资料空间 · ${organization.workspaceName}` : '资料空间'}
      onClose={organization.closeMemory}
    >
      <MemoryContents key={organization.scope} organization={organization} />
    </OrganizationDialog>
  );
}
