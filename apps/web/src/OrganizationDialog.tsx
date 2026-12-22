import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { X } from 'lucide-react';
import type { SessionSummary } from '@omuvo/protocol/v1';
import {
  localDirectory,
  type Destination,
  type Organization,
  type Workspace,
} from './organization';

export function OrganizationDialog({
  title,
  children,
  onClose,
}: {
  title: string;
  children: ReactNode;
  onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useId();
  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  return (
    <dialog
      ref={dialog}
      aria-labelledby={heading}
      className="organization-dialog"
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
    >
      <header>
        <h2 id={heading}>{title}</h2>
        <button type="button" className="icon-button" aria-label="关闭" onClick={onClose}>
          <X size={17} />
        </button>
      </header>
      <div className="organization-dialog-body">{children}</div>
    </dialog>
  );
}

export type OrganizationAction =
  | { kind: 'workspace' }
  | { kind: 'project'; workspace: Workspace }
  | { kind: 'promote'; workspace: Workspace }
  | { kind: 'move'; session: SessionSummary }
  | { kind: 'directory'; title: string };

export function OrganizationActionDialog({
  action,
  organization,
  onClose,
}: {
  action: OrganizationAction;
  organization: Organization;
  onClose: () => void;
}) {
  const [name, setName] = useState('');
  const [directory, setDirectory] = useState('');
  const [target, setTarget] = useState<string>(() => {
    if (action.kind !== 'move') return '';
    const selected = organization.assignments[action.session.sessionId];
    return selected?.projectId ?? selected?.workspaceId ?? '';
  });

  const moving = action.kind === 'move';
  const promoting = action.kind === 'promote';
  const creating = action.kind === 'workspace' || action.kind === 'project';
  const needsDirectory = action.kind === 'project' || promoting;
  const targetWorkspace = organization.workspaces.find(({ id }) => id === target);
  const duplicate =
    (action.kind === 'workspace' &&
      organization.workspaces.some(
        (group) => group.name.toLowerCase() === name.trim().toLowerCase(),
      )) ||
    (action.kind === 'project' &&
      action.workspace.projects.some(
        (project) => project.name.toLowerCase() === name.trim().toLowerCase(),
      )) ||
    (promoting &&
      targetWorkspace?.projects.some(
        (project) => project.name.toLowerCase() === action.workspace.name.toLowerCase(),
      ));
  const targets = promoting
    ? organization.workspaces.filter(({ id }) => id !== action.workspace.id)
    : organization.workspaces;
  const blocked = promoting && (action.workspace.projects.length > 0 || targets.length === 0);
  const valid =
    !duplicate &&
    (!creating || Boolean(name.trim())) &&
    (!needsDirectory || directory === 'local') &&
    (!promoting || (!blocked && Boolean(targetWorkspace)));

  if (action.kind === 'directory') {
    return (
      <OrganizationDialog title={action.title} onClose={onClose}>
        <p>{localDirectory}</p>
        <p className="organization-muted">目录由运行层配置。归类调整保留现有会话的执行目录。</p>
      </OrganizationDialog>
    );
  }
  const title =
    action.kind === 'workspace'
      ? '新建工作区'
      : action.kind === 'project'
        ? `在「${action.workspace.name}」中新建项目`
        : promoting
          ? `将「${action.workspace.name}」转为项目`
          : '移动会话';

  return (
    <OrganizationDialog title={title} onClose={onClose}>
      {blocked ? (
        <p>
          {action.workspace.projects.length
            ? '这个工作区包含子项目，无法直接转换。'
            : '请先创建一个工作区来接收此项目。'}
        </p>
      ) : (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            if (!valid) return;
            switch (action.kind) {
              case 'workspace':
                organization.createWorkspace(name.trim());
                break;
              case 'project':
                organization.createProject(action.workspace.id, name.trim());
                break;
              case 'promote':
                organization.promote(action.workspace.id, target);
                break;
              case 'move': {
                let destination: Destination | null = null;
                for (const group of organization.workspaces) {
                  if (group.id === target) destination = { workspaceId: group.id };
                  const project = group.projects.find(({ id }) => id === target);
                  if (project) destination = { workspaceId: group.id, projectId: project.id };
                }
                organization.assign(action.session.sessionId, destination);
              }
            }
            onClose();
          }}
        >
          {creating && (
            <label>
              {action.kind === 'workspace' ? '工作区名称' : '项目名称'}
              <input
                required
                maxLength={60}
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
            </label>
          )}
          {(moving || promoting) && (
            <label>
              {promoting ? '目标工作区' : '目标位置'}
              <select
                required={promoting}
                value={target}
                onChange={(event) => setTarget(event.target.value)}
              >
                <option value="">{promoting ? '选择工作区' : '未归类'}</option>
                {targets.map((group) => (
                  <optgroup key={group.id} label={group.name}>
                    <option value={group.id}>{group.name}</option>
                    {moving &&
                      group.projects.map((project) => (
                        <option value={project.id} key={project.id}>
                          {group.name} / {project.name}
                        </option>
                      ))}
                  </optgroup>
                ))}
              </select>
            </label>
          )}
          {needsDirectory && (
            <label>
              项目文件夹
              <select
                required
                value={directory}
                onChange={(event) => setDirectory(event.target.value)}
              >
                <option value="">选择文件夹</option>
                <option value="local">{localDirectory}</option>
              </select>
              <span className="organization-muted">当前仅支持运行层配置的目录。</span>
            </label>
          )}
          {promoting && (
            <p className="organization-muted">
              会话和草稿随项目关联，并保留原执行目录。原工作区记忆单独归档。
            </p>
          )}
          {moving && <p className="organization-muted">移动会话会保留原执行目录。</p>}
          {duplicate && <p role="alert">目标位置已有同名条目。</p>}
          <footer>
            <button type="button" onClick={onClose}>
              取消
            </button>
            <button type="submit" className="organization-primary" disabled={!valid}>
              {promoting
                ? '确认转为项目'
                : moving
                  ? '移动'
                  : action.kind === 'workspace'
                    ? '创建工作区'
                    : '创建项目'}
            </button>
          </footer>
        </form>
      )}
    </OrganizationDialog>
  );
}
