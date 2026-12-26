import { useState, useSyncExternalStore, type ChangeEvent, type ReactNode } from 'react';
import { CircleHelp, FileText, Moon, RotateCcw, Sun } from 'lucide-react';
import {
  Badge,
  BrandMark,
  Button,
  ContextChip,
  ContextRing,
  Dialog,
  DropdownMenu,
  IconButton,
  Input,
  Popover,
  ScrollArea,
  SegmentedTabs,
  Select,
  StatusPill,
  Switch,
  Tooltip,
  TreeRow,
} from '@omuvo/ui';
import '@omuvo/ui/primitives.css';
import './design-system.css';

const sessions = [
  '设计令牌',
  '快捷键配置',
  '消息历史',
  '布局偏好',
  '审批流程',
  '工具调用',
  '代码高亮',
  '项目索引',
  '会话搜索',
  '字体回退',
  '窗口恢复',
  '版本说明',
];
const modes = [
  { value: 'read', label: '阅读' },
  { value: 'edit', label: '编辑' },
];
const views = [
  { value: 'all', label: '全部' },
  { value: 'unread', label: '未读' },
  { value: 'pinned', label: '置顶' },
];

function Sample({ name, children }: { name: string; children: ReactNode }) {
  return (
    <div className="ds-sample">
      <code>{name}</code>
      <div>{children}</div>
    </div>
  );
}

function ThemeButton() {
  const appearance = window.omuvoAppearance;
  const dark =
    useSyncExternalStore(appearance.subscribe, () => document.documentElement.dataset.theme) ===
    'dark';
  return (
    <Button onClick={() => appearance.set(dark ? 'light' : 'dark')}>
      {dark ? <Sun size={14} aria-hidden /> : <Moon size={14} aria-hidden />}
      {dark ? '切换浅色' : '切换深色'}
    </Button>
  );
}

export function DesignSystem() {
  const [names, setNames] = useState(sessions);
  const [current, setCurrent] = useState(0);
  const selected = names[current];
  const [draft, setDraft] = useState(sessions[0]);
  const [mode, setMode] = useState('read');
  const [view, setView] = useState('all');
  const [attached, setAttached] = useState(true);
  const [pinned, setPinned] = useState(false);

  function choose(index: number) {
    setCurrent(index);
    setDraft(names[index]);
    setPinned(false);
  }

  function changeDraft(event: ChangeEvent<HTMLInputElement>) {
    setDraft(event.target.value);
  }

  function rename() {
    const name = draft.trim();
    setNames(names.map((previous, index) => (index === current ? name : previous)));
    setDraft(name);
  }

  return (
    <div className="ds-preview">
      <header>
        <BrandMark />
        <strong>omuvo</strong>
        <h1>组件橱窗</h1>
        <ThemeButton />
      </header>
      <aside>
        <h2>会话样本</h2>
        <code>TreeRow · ScrollArea</code>
        <ScrollArea className="ds-sessions">
          {sessions.map((key, index) => (
            <TreeRow key={key} selected={current === index} onClick={() => choose(index)}>
              {names[index]}
            </TreeRow>
          ))}
        </ScrollArea>
      </aside>
      <main>
        <section>
          <h2>输入与选择</h2>
          <Sample name="Input">
            <Input aria-label="会话名称" value={draft} onChange={changeDraft} />
          </Sample>
          <Sample name="Button">
            <Button disabled={!draft.trim() || draft.trim() === selected} onClick={rename}>
              应用名称
            </Button>
          </Sample>
          <Sample name="IconButton">
            <IconButton aria-label="还原名称" onClick={() => setDraft(selected)}>
              <RotateCcw size={15} aria-hidden />
            </IconButton>
          </Sample>
          <Sample name="Select">
            <Select aria-label="工作模式" value={mode} onValueChange={setMode} options={modes} />
          </Sample>
          <Sample name="SegmentedTabs">
            <SegmentedTabs
              aria-label="会话视图"
              value={view}
              onValueChange={setView}
              options={views}
            />
          </Sample>
          <Sample name="Switch">
            <Switch aria-label="附加文档" checked={attached} onCheckedChange={setAttached} />
            附加文档
          </Sample>
        </section>
        <section>
          <h2>浮层与反馈</h2>
          <Sample name="DropdownMenu">
            <DropdownMenu
              trigger={<Button>会话操作</Button>}
              items={[
                { label: pinned ? '取消置顶' : '置顶会话', onSelect: () => setPinned(!pinned) },
                { label: '清空名称', onSelect: () => setDraft('') },
              ]}
            />
          </Sample>
          <Sample name="Dialog">
            <Dialog trigger={<Button>查看详情</Button>} title="会话详情">
              <p>
                {selected} · {modes.find((item) => item.value === mode)?.label}
              </p>
              <Input aria-label="编辑名称" value={draft} onChange={changeDraft} />
            </Dialog>
          </Sample>
          <Sample name="Popover">
            <Popover trigger={<Button>查看上下文</Button>}>
              <p>{attached ? '已附加 DESIGN.md' : '未附加文档'}</p>
              <Button onClick={() => setAttached(!attached)}>
                {attached ? '移除文档' : '添加文档'}
              </Button>
            </Popover>
          </Sample>
          <Sample name="Tooltip">
            <Tooltip content="样本仅在当前页面生效">
              <IconButton aria-label="了解样本">
                <CircleHelp size={15} aria-hidden />
              </IconButton>
            </Tooltip>
          </Sample>
        </section>
        <section>
          <h2>状态与上下文</h2>
          <Sample name="Badge">
            <Badge>{pinned ? '已置顶' : '未置顶'}</Badge>
          </Sample>
          <Sample name="StatusPill">
            <StatusPill>空闲</StatusPill>
            <StatusPill tone="success">已完成</StatusPill>
            <StatusPill tone="warning">待确认</StatusPill>
            <StatusPill tone="error">失败</StatusPill>
          </Sample>
          <Sample name="ContextChip">
            {attached ? (
              <ContextChip>
                <FileText size={14} aria-hidden />
                DESIGN.md
              </ContextChip>
            ) : (
              '未附加文档'
            )}
          </Sample>
          <Sample name="ContextRing">
            <span className="ds-meter">
              <ContextRing value={64} />
              64%
            </span>
            <span className="ds-meter">
              <ContextRing value={0} />
              0%
            </span>
            <span className="ds-meter">
              <ContextRing />
              未知
            </span>
          </Sample>
        </section>
      </main>
      <footer>
        <span aria-live="polite">
          {selected} · {views.find((item) => item.value === view)?.label}
        </span>
        <span>本地示例 · 16 个组件</span>
      </footer>
    </div>
  );
}
