import { useState } from 'react';
import { MessageSquare, PanelLeftClose, Plus, Search } from 'lucide-react';
import type { SessionSummary } from '@omuvo/protocol/v1';
import { BrandMark } from '@omuvo/ui';
import { translate } from './i18n';

interface SidebarProps {
  sessions: SessionSummary[];
  currentId: string | null;
  open: boolean;
  setOpen: (open: boolean) => void;
  onNew: () => void;
  onSelect: (id: string) => void;
  listing: boolean;
  listError: string;
  cursor: string | null;
  onMore: (cursor: string | null) => Promise<void>;
}

export function Sidebar({
  sessions,
  currentId,
  open,
  setOpen,
  onNew,
  onSelect,
  listing,
  listError,
  cursor,
  onMore,
}: SidebarProps) {
  const [query, setQuery] = useState('');
  const visible = sessions.filter((session) =>
    session.title.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()),
  );

  return (
    <aside className={`sidebar ${open ? 'open' : ''}`} aria-label="会话侧栏" inert={!open}>
      <div className="brand-row">
        <div className="identity">
          <BrandMark /> <span>omuvo</span>
        </div>
        <button
          type="button"
          className="icon-button collapse-button"
          onClick={() => setOpen(false)}
          title="收起侧栏"
          aria-label="收起侧栏"
        >
          <PanelLeftClose size={17} />
        </button>
      </div>
      <button type="button" className="new-session" onClick={onNew}>
        <Plus size={17} /> {translate('session.new')}
      </button>
      <label className="search-box">
        <Search size={16} aria-hidden="true" />
        <input
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder="搜索会话"
          aria-label="搜索会话"
        />
      </label>
      <nav className="session-nav" aria-label="会话">
        <h2>会话</h2>
        {visible.length ? (
          visible.map((session) => (
            <button
              type="button"
              key={session.sessionId}
              className={`session-entry ${currentId === session.sessionId ? 'active' : ''}`}
              onClick={() => onSelect(session.sessionId)}
              aria-current={currentId === session.sessionId ? 'page' : undefined}
              title={session.title}
            >
              <MessageSquare size={15} />
              <span>{session.title}</span>
            </button>
          ))
        ) : (
          <p className="sidebar-empty">
            {listing ? '正在读取会话…' : query ? '没有匹配的会话' : '暂无会话'}
          </p>
        )}
        {listError && (
          <p className="sidebar-empty" role="alert">
            {listError}
          </p>
        )}
        {(cursor || listError) && (
          <button
            className="load-more"
            type="button"
            disabled={listing}
            onClick={() => onMore(cursor)}
          >
            {listing ? '正在加载…' : listError ? '重试' : '加载更多'}
          </button>
        )}
      </nav>
      <div className="sidebar-footer">
        <span className="device-mark" aria-hidden="true">
          O
        </span>
        <span>本机工作台</span>
      </div>
    </aside>
  );
}
