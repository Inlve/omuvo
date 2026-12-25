import { memo, useMemo, useState } from 'react';
import {
  ChevronRight,
  Folder,
  Layers,
  MessageSquare,
  MoreHorizontal,
  PanelLeftClose,
  Plus,
  RefreshCw,
  Search,
  SlidersHorizontal,
} from 'lucide-react';
import type { SessionSummary } from '@omuvo/protocol/v1';
import { BrandMark } from '@omuvo/ui';
import type { ActivityBadge } from './activity';
import { describeAgent } from './agent';
import { locale, translate } from './i18n';
import { OrganizationActionDialog, type OrganizationAction } from './OrganizationDialog';
import { organizationNameIssue } from './organizationName';
import type { Destination, Organization } from './organization';
import type { SidebarPreferences } from './workbenchPreferences';
import { workbenchLabels as labels } from './workbenchLabels';
import './sidebar.css';

interface SidebarProps {
  localModelFixture: boolean;
  sessions: SessionSummary[];
  badges: ReadonlyMap<string, ActivityBadge>;
  currentId: string | null;
  open: boolean;
  setOpen: (open: boolean) => void;
  onNew: () => void;
  onSelect: (id: string) => void;
  listing: boolean;
  canList: boolean;
  listError: string;
  unavailableHistory: readonly string[];
  cursor: string | null;
  onMore: (cursor: string | null) => Promise<void>;
  organization: Organization;
  hasGroupDraft: (ownerId: string) => boolean;
  preferences: SidebarPreferences;
  updatePreferences: (value: Partial<SidebarPreferences>) => void;
}

function activityDate({ updatedAt, createdAt }: SessionSummary) {
  if (updatedAt && Number.isFinite(Date.parse(updatedAt))) return updatedAt;
  if (createdAt && Number.isFinite(Date.parse(createdAt))) return createdAt;
  return undefined;
}

export const Sidebar = memo(function Sidebar({
  localModelFixture,
  sessions,
  badges,
  currentId,
  open,
  setOpen,
  onNew,
  onSelect,
  listing,
  canList,
  listError,
  unavailableHistory,
  cursor,
  onMore,
  organization,
  hasGroupDraft,
  preferences: { order, showDates, showUnassigned },
  updatePreferences,
}: SidebarProps) {
  const [query, setQuery] = useState('');
  const [action, setAction] = useState<OrganizationAction | null>(null);
  const [menu, setMenu] = useState('');
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const search = query.trim().toLocaleLowerCase();
  const visible = useMemo(() => {
    const filtered = sessions.filter((session) => {
      const assigned = organization.assignments[session.sessionId];
      const workspace = organization.workspaces.find(({ id }) => id === assigned?.workspaceId);
      const project = workspace?.projects.find(({ id }) => id === assigned?.projectId);
      return [session.title, workspace?.name, project?.name]
        .join(' ')
        .toLocaleLowerCase()
        .includes(search);
    });
    if (order === 'title') {
      filtered.sort((first, second) => first.title.localeCompare(second.title));
    } else {
      const timestamps = new Map<string, number>();
      for (const session of filtered) {
        const raw = activityDate(session);
        if (raw) timestamps.set(session.sessionId, Date.parse(raw));
      }
      filtered.sort((first, second) => {
        const firstDate = timestamps.get(first.sessionId);
        const secondDate = timestamps.get(second.sessionId);
        if (firstDate === secondDate) return 0;
        if (firstDate === undefined) return 1;
        if (secondDate === undefined) return -1;
        return secondDate - firstDate;
      });
    }
    return filtered;
  }, [order, organization.assignments, organization.workspaces, search, sessions]);

  function start(destination: Destination | null) {
    organization.setDraftLocation(destination);
    setMenu('');
    onNew();
  }

  function show(next: OrganizationAction) {
    setMenu('');
    setAction(next);
  }

  function setExpanded(id: string) {
    setCollapsed((previous) => {
      const next = new Set(previous);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }

  function row(session: SessionSummary) {
    const active = currentId === session.sessionId;
    const agent = describeAgent(session, localModelFixture);
    const date = showDates ? activityDate(session) : undefined;
    const badge = badges.get(session.sessionId);
    const status = badge?.kind && labels.sessionActivity[badge.kind];
    return (
      <div className={`organization-row ${active ? 'current' : ''}`} key={session.sessionId}>
        <button
          type="button"
          className={`session-entry ${active ? 'active' : ''}`}
          onClick={() => {
            setMenu('');
            onSelect(session.sessionId);
          }}
          aria-current={active ? 'page' : undefined}
          aria-description={[agent, status, badge?.unread && labels.unreadResult]
            .filter(Boolean)
            .join(' · ')}
          title={session.title}
        >
          <MessageSquare size={14} />
          <span>{session.title}</span>
          <small className="session-agent" title={agent} aria-hidden="true">
            {agent}
          </small>
          {status && (
            <small className="session-activity" title={status} aria-hidden="true">
              {status}
            </small>
          )}
          {badge?.unread && (
            <span className="session-unread" title={labels.unreadResult} aria-hidden="true" />
          )}
          {date && <time dateTime={date}>{new Date(date).toLocaleDateString()}</time>}
        </button>
        <button
          type="button"
          className="icon-button organization-action"
          title="移动会话"
          aria-label={`移动会话：${session.title}`}
          onClick={() => show({ kind: 'move', session })}
        >
          <MoreHorizontal size={15} />
        </button>
      </div>
    );
  }

  function branch(
    id: string,
    name: string,
    kind: 'workspace' | 'project',
    actions: React.ReactNode,
  ) {
    const Icon = kind === 'workspace' ? Layers : Folder;
    return (
      <>
        <div className="organization-row">
          <button
            type="button"
            className="organization-branch"
            aria-expanded={!collapsed.has(id)}
            onClick={() => setExpanded(id)}
          >
            <ChevronRight size={13} className="organization-chevron" />
            <Icon size={14} />
            <span>{name}</span>
          </button>
          <button
            type="button"
            className="icon-button organization-action"
            aria-label={`${name} 操作`}
            title={`${name} 操作`}
            aria-expanded={menu === id}
            onClick={() => setMenu(menu === id ? '' : id)}
          >
            <MoreHorizontal size={15} />
          </button>
        </div>
        {menu === id && <div className="organization-menu">{actions}</div>}
      </>
    );
  }

  const unassigned = useMemo(
    () => visible.filter(({ sessionId }) => !organization.assignments[sessionId]),
    [organization.assignments, visible],
  );
  const sessionTitles = useMemo(
    () => new Map(sessions.map(({ sessionId, title }) => [sessionId, title])),
    [sessions],
  );
  const waiting = useMemo(
    () => [...badges].filter(([, badge]) => badge.kind === 'approval' || badge.kind === 'input'),
    [badges],
  );

  return (
    <>
      <aside
        className={`sidebar ${open ? 'open' : ''}`}
        aria-label="会话侧栏"
        inert={!open}
        onKeyDown={(event) => {
          if (event.key === 'Escape' && menu) setMenu('');
        }}
      >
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
        <button type="button" className="new-session" onClick={() => start(null)}>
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
          {waiting.length > 0 && (
            <section className="organization-section session-attention">
              <h2>{labels.sessionAttention}</h2>
              {waiting.map(([id, badge]) => (
                <button
                  key={id}
                  type="button"
                  className="session-entry"
                  onClick={() => onSelect(id)}
                >
                  <span>{sessionTitles.get(id) ?? labels.backgroundSession}</span>
                  <small className="session-activity">
                    {labels.sessionActivity[badge.kind === 'approval' ? 'approval' : 'input']}
                  </small>
                </button>
              ))}
            </section>
          )}
          {showUnassigned && unassigned.length > 0 && (
            <section className="organization-section">
              <h2>未归类</h2>
              {unassigned.map(row)}
            </section>
          )}
          <section className="organization-section">
            <div className="organization-heading">
              <h2>工作区</h2>
              {canList && (
                <button
                  type="button"
                  className="icon-button organization-action"
                  aria-label={labels.refreshHistory}
                  title={labels.refreshHistory}
                  disabled={listing}
                  onClick={() => onMore(null)}
                >
                  <RefreshCw size={15} aria-hidden="true" />
                </button>
              )}
              <button
                type="button"
                className="icon-button organization-action"
                aria-label="新建工作区"
                title="新建工作区"
                onClick={() => show({ kind: 'workspace' })}
              >
                <Plus size={15} />
              </button>
              <button
                type="button"
                className="icon-button organization-action"
                aria-label="会话列表设置"
                title="会话列表设置"
                aria-expanded={menu === 'settings'}
                onClick={() => setMenu(menu === 'settings' ? '' : 'settings')}
              >
                <SlidersHorizontal size={15} />
              </button>
            </div>
            {menu === 'settings' && (
              <div className="organization-menu organization-settings">
                <label>
                  排序
                  <select
                    value={order}
                    onChange={(event) =>
                      updatePreferences({
                        order: event.target.value === 'title' ? 'title' : 'recent',
                      })
                    }
                  >
                    <option value="recent">最近活动</option>
                    <option value="title">标题</option>
                  </select>
                </label>
                <label>
                  <input
                    type="checkbox"
                    checked={showUnassigned}
                    onChange={(event) =>
                      updatePreferences({ showUnassigned: event.target.checked })
                    }
                  />
                  显示未归类会话
                </label>
                <label>
                  <input
                    type="checkbox"
                    checked={showDates}
                    onChange={(event) => updatePreferences({ showDates: event.target.checked })}
                  />
                  显示会话日期
                </label>
              </div>
            )}
            {organization.workspaces.map((workspace) => {
              const workspaceId = workspace.id;
              const matching = visible.filter(
                ({ sessionId }) => organization.assignments[sessionId]?.workspaceId === workspaceId,
              );
              if (
                search &&
                !matching.length &&
                !workspace.name.toLocaleLowerCase().includes(search) &&
                !workspace.projects.some(({ name }) => name.toLocaleLowerCase().includes(search))
              )
                return null;
              return (
                <div key={workspaceId}>
                  {branch(
                    workspaceId,
                    workspace.name,
                    'workspace',
                    <>
                      <button type="button" onClick={() => start({ workspaceId })}>
                        在这里新建对话
                      </button>
                      <button type="button" onClick={() => show({ kind: 'project', workspace })}>
                        新建项目
                      </button>
                      <button type="button" onClick={() => show({ kind: 'promote', workspace })}>
                        转为项目
                      </button>
                      <button
                        type="button"
                        onClick={() =>
                          show({
                            kind: 'remove',
                            destination: { workspaceId },
                            name: workspace.name,
                          })
                        }
                      >
                        {labels.removeWorkspaceGroup}
                      </button>
                      {organizationNameIssue(workspace.name) && (
                        <button
                          type="button"
                          onClick={() =>
                            show({
                              kind: 'rename',
                              destination: { workspaceId },
                              name: workspace.name,
                            })
                          }
                        >
                          {labels.renameWorkspace}
                        </button>
                      )}
                    </>,
                  )}
                  {(!collapsed.has(workspaceId) || search) && (
                    <div className="organization-children">
                      {workspace.projects.map((project) => {
                        const projectId = project.id;
                        const entries = matching.filter(
                          ({ sessionId }) =>
                            organization.assignments[sessionId]?.projectId === projectId,
                        );
                        if (
                          search &&
                          !entries.length &&
                          !project.name.toLocaleLowerCase().includes(search)
                        )
                          return null;
                        return (
                          <div key={projectId}>
                            {branch(
                              projectId,
                              project.name,
                              'project',
                              <>
                                <button
                                  type="button"
                                  onClick={() => start({ workspaceId, projectId })}
                                >
                                  在这里新建对话
                                </button>
                                <button
                                  type="button"
                                  onClick={() =>
                                    show({ kind: 'directory', title: `${project.name} · 绑定目录` })
                                  }
                                >
                                  查看绑定目录
                                </button>
                                <button
                                  type="button"
                                  onClick={() =>
                                    show({
                                      kind: 'remove',
                                      destination: { workspaceId, projectId },
                                      name: project.name,
                                    })
                                  }
                                >
                                  {labels.removeProjectGroup}
                                </button>
                                {organizationNameIssue(project.name) && (
                                  <button
                                    type="button"
                                    onClick={() =>
                                      show({
                                        kind: 'rename',
                                        destination: { workspaceId, projectId },
                                        name: project.name,
                                      })
                                    }
                                  >
                                    {labels.renameProject}
                                  </button>
                                )}
                              </>,
                            )}
                            {(!collapsed.has(projectId) || search) && (
                              <div className="organization-children">{entries.map(row)}</div>
                            )}
                          </div>
                        );
                      })}
                      {matching
                        .filter(({ sessionId }) => !organization.assignments[sessionId]?.projectId)
                        .map(row)}
                    </div>
                  )}
                </div>
              );
            })}
          </section>
          {!visible.length && (
            <p className="sidebar-empty">
              {listing ? '正在读取会话…' : query ? '没有匹配的会话' : '暂无会话'}
            </p>
          )}
          {listError && (
            <p className="sidebar-empty" role="alert">
              {listError}
            </p>
          )}
          {unavailableHistory.length > 0 && (
            <p className="sidebar-empty" role="status">
              {labels.historyUnavailable(new Intl.ListFormat(locale).format(unavailableHistory))}
            </p>
          )}
          {(listError || unavailableHistory.length > 0) && (
            <button
              className="load-more"
              type="button"
              disabled={listing}
              onClick={() => onMore(null)}
            >
              {labels.retryHistory}
            </button>
          )}
          {cursor && (
            <button
              className="load-more"
              type="button"
              disabled={listing}
              onClick={() => onMore(cursor)}
            >
              {listing ? '正在加载…' : '加载更多'}
            </button>
          )}
        </nav>
        {organization.removedArchives.length > 0 && (
          <button className="load-more" type="button" onClick={() => show({ kind: 'archive' })}>
            {labels.removedGroupArchives}
          </button>
        )}
        {organization.workspaces.length > 0 && (
          <p className="organization-session-notice">归类与工作区记忆仅保留在此窗口。</p>
        )}
      </aside>
      {action && (
        <OrganizationActionDialog
          action={action}
          organization={organization}
          hasGroupDraft={hasGroupDraft}
          onClose={() => setAction(null)}
        />
      )}
    </>
  );
});
