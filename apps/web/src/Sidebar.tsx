import { memo, useMemo, useState } from 'react';
import {
  ChevronRight,
  Folder,
  Layers,
  MoreHorizontal,
  PanelLeftClose,
  Plus,
  RefreshCw,
  Search,
  SlidersHorizontal,
} from 'lucide-react';
import type { SessionSummary } from '@omuvo/protocol/v1';
import { Badge, Button, IconButton, Input, Select, Switch, TreeRow } from '@omuvo/ui';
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
  narrow: boolean;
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
  for (const value of [updatedAt, createdAt]) {
    if (!value) continue;
    const timestamp = Date.parse(value);
    if (Number.isFinite(timestamp)) return { value, timestamp };
  }
}

export const Sidebar = memo(function Sidebar({
  localModelFixture,
  sessions,
  badges,
  currentId,
  open,
  narrow,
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
  const { assignments, workspaces } = organization;
  const dates = useMemo(
    () => new Map(sessions.map((session) => [session.sessionId, activityDate(session)])),
    [sessions],
  );
  const visible = useMemo(() => {
    const filtered = sessions.filter((session) => {
      if (!search) return true;
      const assigned = assignments[session.sessionId];
      const workspace = workspaces.find(({ id }) => id === assigned?.workspaceId);
      const project = workspace?.projects.find(({ id }) => id === assigned?.projectId);
      return [session.title, workspace?.name, project?.name]
        .join(' ')
        .toLocaleLowerCase()
        .includes(search);
    });
    return filtered.sort((first, second) => {
      if (order === 'title') return first.title.localeCompare(second.title);
      const firstDate = dates.get(first.sessionId)?.timestamp;
      const secondDate = dates.get(second.sessionId)?.timestamp;
      if (firstDate === secondDate) return 0;
      if (firstDate === undefined) return 1;
      if (secondDate === undefined) return -1;
      return secondDate - firstDate;
    });
  }, [sessions, search, assignments, workspaces, order, dates]);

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
    const date = showDates ? dates.get(session.sessionId)?.value : undefined;
    const badge = badges.get(session.sessionId);
    const status = badge?.kind && labels.sessionActivity[badge.kind];
    return (
      <div
        className="tree-entry"
        data-session-row=""
        data-activity={badge?.kind}
        key={session.sessionId}
      >
        <TreeRow
          selected={active}
          aria-label={session.title}
          onClick={() => {
            setMenu('');
            onSelect(session.sessionId);
          }}
          aria-current={active ? 'page' : undefined}
          aria-description={[agent, status, badge?.unread && labels.unreadResult]
            .filter(Boolean)
            .join(' · ')}
        >
          <span className="tree-label" title={session.title}>
            {session.title}
          </span>
          <Badge data-session-agent="" title={agent} aria-hidden="true">
            {agent}
          </Badge>
          {status && (
            <small data-session-activity="" title={status} aria-hidden="true">
              {status}
            </small>
          )}
          {badge?.unread && (
            <span data-session-unread="" title={labels.unreadResult} aria-hidden="true" />
          )}
          {date && <time dateTime={date}>{new Date(date).toLocaleDateString()}</time>}
        </TreeRow>
        <IconButton
          title="移动会话"
          aria-label={`移动会话：${session.title}`}
          onClick={() => show({ kind: 'move', session })}
        >
          <MoreHorizontal size={15} />
        </IconButton>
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
        <div className="tree-entry" data-group-kind={kind}>
          <TreeRow
            data-group-toggle=""
            aria-pressed={undefined}
            aria-expanded={Boolean(search) || !collapsed.has(id)}
            onClick={() => setExpanded(id)}
          >
            <ChevronRight size={13} className="organization-chevron" />
            <Icon size={14} />
            <span className="tree-label">{name}</span>
          </TreeRow>
          <IconButton
            aria-label={`${name} 操作`}
            title={`${name} 操作`}
            aria-expanded={menu === id}
            onClick={() => setMenu(menu === id ? '' : id)}
          >
            <MoreHorizontal size={15} />
          </IconButton>
        </div>
        {menu === id && <div className="organization-menu">{actions}</div>}
      </>
    );
  }

  const unassigned = useMemo(
    () => visible.filter(({ sessionId }) => !assignments[sessionId]),
    [visible, assignments],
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
        className="sidebar"
        aria-label="会话侧栏"
        inert={!open}
        onKeyDown={(event) => {
          if (event.key === 'Escape' && menu) {
            event.preventDefault();
            setMenu('');
          }
        }}
      >
        <div className="sidebar-tools">
          <Button className="new-session" onClick={() => start(null)}>
            <Plus size={15} />
            {translate('session.new')}
          </Button>
          {narrow && (
            <IconButton onClick={() => setOpen(false)} aria-label="收起侧栏">
              <PanelLeftClose size={16} />
            </IconButton>
          )}
        </div>
        <label className="search-box">
          <Search size={16} aria-hidden="true" />
          <Input
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="搜索会话"
            aria-label="搜索会话"
          />
        </label>
        <nav className="session-nav" aria-label="会话">
          {waiting.length > 0 && (
            <section className="organization-section" aria-label={labels.sessionAttention}>
              <h2>{labels.sessionAttention}</h2>
              {waiting.map(([id, badge]) => (
                <TreeRow key={id} selected={currentId === id} onClick={() => onSelect(id)}>
                  <span className="tree-label">
                    {sessionTitles.get(id) ?? labels.backgroundSession}
                  </span>
                  <small data-session-activity="">
                    {labels.sessionActivity[badge.kind === 'approval' ? 'approval' : 'input']}
                  </small>
                </TreeRow>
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
                <IconButton
                  aria-label={labels.refreshHistory}
                  title={labels.refreshHistory}
                  disabled={listing}
                  onClick={() => onMore(null)}
                >
                  <RefreshCw size={15} aria-hidden="true" />
                </IconButton>
              )}
              <IconButton
                aria-label="新建工作区"
                title="新建工作区"
                onClick={() => show({ kind: 'workspace' })}
              >
                <Plus size={15} />
              </IconButton>
              <IconButton
                aria-label="会话列表设置"
                title="会话列表设置"
                aria-expanded={menu === 'settings'}
                onClick={() => setMenu(menu === 'settings' ? '' : 'settings')}
              >
                <SlidersHorizontal size={15} />
              </IconButton>
            </div>
            {menu === 'settings' && (
              <div className="organization-menu organization-settings">
                <div className="layout-choice">
                  排序
                  <Select
                    aria-label="排序"
                    value={order}
                    options={[
                      { value: 'recent', label: '最近活动' },
                      { value: 'title', label: '标题' },
                    ]}
                    onValueChange={(value) =>
                      updatePreferences({ order: value === 'title' ? 'title' : 'recent' })
                    }
                  />
                </div>
                <label>
                  显示未归类会话
                  <Switch
                    aria-label="显示未归类会话"
                    checked={showUnassigned}
                    onCheckedChange={(checked) => updatePreferences({ showUnassigned: checked })}
                  />
                </label>
                <label>
                  显示会话日期
                  <Switch
                    aria-label="显示会话日期"
                    checked={showDates}
                    onCheckedChange={(checked) => updatePreferences({ showDates: checked })}
                  />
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
                      <Button type="button" onClick={() => start({ workspaceId })}>
                        在这里新建对话
                      </Button>
                      <Button type="button" onClick={() => show({ kind: 'project', workspace })}>
                        新建项目
                      </Button>
                      <Button type="button" onClick={() => show({ kind: 'promote', workspace })}>
                        转为项目
                      </Button>
                      <Button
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
                      </Button>
                      {organizationNameIssue(workspace.name) && (
                        <Button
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
                        </Button>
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
                                <Button
                                  type="button"
                                  onClick={() => start({ workspaceId, projectId })}
                                >
                                  在这里新建对话
                                </Button>
                                <Button
                                  type="button"
                                  onClick={() =>
                                    show({ kind: 'directory', title: `${project.name} · 绑定目录` })
                                  }
                                >
                                  查看绑定目录
                                </Button>
                                <Button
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
                                </Button>
                                {organizationNameIssue(project.name) && (
                                  <Button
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
                                  </Button>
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
            <Button
              className="load-more"
              type="button"
              disabled={listing}
              onClick={() => onMore(null)}
            >
              {labels.retryHistory}
            </Button>
          )}
          {cursor && (
            <Button
              className="load-more"
              type="button"
              disabled={listing}
              onClick={() => onMore(cursor)}
            >
              {listing ? '正在加载…' : '加载更多'}
            </Button>
          )}
        </nav>
        {organization.removedArchives.length > 0 && (
          <Button className="load-more" type="button" onClick={() => show({ kind: 'archive' })}>
            {labels.removedGroupArchives}
          </Button>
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
