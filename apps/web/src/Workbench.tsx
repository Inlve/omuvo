import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type Dispatch,
  type ReactNode,
  type SetStateAction,
} from 'react';
import {
  FolderOpen,
  GitPullRequest,
  MessageSquare,
  RefreshCw,
  Settings,
  Search,
  PanelLeftOpen,
  Terminal,
  X,
} from 'lucide-react';
import { Group, Panel, Separator, usePanelRef } from 'react-resizable-panels';
import { BrandMark, Button, IconButton, Input, SegmentedTabs, StatusPill, Switch } from '@omuvo/ui';
import type { SessionSummary } from '@omuvo/protocol/v1';
import { CommandPalette } from './CommandPalette';
import { translate } from './i18n';
import { workbenchLabels as labels } from './workbenchLabels';
import { ThemeSettings } from './ThemeSettings';
import type { SendShortcut } from './composerDraft';

import {
  defaultLayout,
  layoutWidthBounds,
  normalizeLayoutWidth,
  type Layout,
  type LayoutWidth,
} from './workbenchPreferences';

type Activity = 'conversation' | 'reviews';

export function useNarrowWorkbench(setOpen: (open: boolean) => void) {
  const [narrow, setNarrow] = useState(() => matchMedia('(max-width: 680px)').matches);
  useEffect(() => {
    const query = matchMedia('(max-width: 680px)');
    const update = () => {
      setNarrow(query.matches);
      setOpen(!query.matches);
    };
    query.addEventListener('change', update);
    return () => query.removeEventListener('change', update);
  }, [setOpen]);
  return narrow;
}

export function Workbench({
  agentName,
  modelStatus,
  open,
  setOpen,
  narrow,
  sidebar,
  heading,
  headerActions,
  sessions,
  onSelect,
  onNew,
  children,
  onMemory,
  label,
  statusClass,
  runtimeState,
  onRetry,
  sendShortcut,
  setSendShortcut,
  layout,
  setLayout,
  continuitySettings,
}: {
  agentName: string;
  modelStatus?: string;
  open: boolean;
  setOpen: (open: boolean) => void;
  narrow: boolean;
  sidebar: ReactNode;
  heading: ReactNode;
  headerActions: ReactNode;
  sessions: SessionSummary[];
  onSelect: (id: string) => void;
  onNew: () => void;
  children: ReactNode;
  onMemory: () => void;
  label: string;
  statusClass: string;
  runtimeState: string;
  onRetry?: () => void;
  sendShortcut: SendShortcut;
  setSendShortcut: (shortcut: SendShortcut) => void;
  layout: Layout;
  setLayout: Dispatch<SetStateAction<Layout>>;
  continuitySettings: ReactNode;
}) {
  const [selectedActivity, setActivity] = useState<Activity>('conversation');
  const activity = layout.showReviews ? selectedActivity : 'conversation';
  const settings = useRef<HTMLDialogElement>(null);
  const quota = useRef<HTMLDialogElement>(null);
  const panel = usePanelRef();
  const group = useRef<HTMLDivElement>(null);
  const separator = useRef<HTMLDivElement>(null);
  const sidebarToggle = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef(false);
  const sidebarSlot = useRef<HTMLDivElement>(null);
  const [palette, setPalette] = useState(false);
  const showSidebar = open && activity === 'conversation';
  const docked = showSidebar && !narrow;
  const right = layout.sidebarPosition === 'right';
  const drawer = narrow && showSidebar;
  const layoutStyle = {
    '--sidebar-width': layout.sidebarWidth + 'px',
    '--content-width': layout.readingWidth + 'px',
  } as CSSProperties;

  useLayoutEffect(() => {
    if (docked) panel.current?.resize(layout.sidebarWidth);
    else panel.current?.collapse();
  }, [docked, layout.sidebarWidth, panel, right]);

  useLayoutEffect(() => {
    if (drawer) sidebarSlot.current?.querySelector('button')?.focus();
    else if (returnFocus.current) {
      returnFocus.current = false;
      sidebarToggle.current?.focus();
    }
  }, [drawer]);

  useEffect(() => {
    function shortcut(event: KeyboardEvent) {
      if (
        event.defaultPrevented ||
        event.isComposing ||
        document.querySelector('dialog[open], [role="listbox"]')
      )
        return;
      if (
        (event.metaKey || event.ctrlKey) &&
        !event.altKey &&
        !event.shiftKey &&
        event.key.toLowerCase() === 'k'
      ) {
        event.preventDefault();
        setPalette(true);
      } else if (drawer && event.key === 'Escape') {
        returnFocus.current = true;
        setOpen(false);
      }
    }
    window.addEventListener('keydown', shortcut);
    return () => window.removeEventListener('keydown', shortcut);
  }, [drawer, setOpen]);

  function resizeWidth(key: LayoutWidth, width: number) {
    setLayout((previous) => ({
      ...previous,
      [key]: normalizeLayoutWidth(key, width),
    }));
  }

  function conversation() {
    setActivity('conversation');
    if (narrow) setOpen(false);
  }

  function library() {
    conversation();
    onMemory();
  }

  const side = (
    <Panel
      key="sessions"
      id="sessions"
      panelRef={panel}
      groupResizeBehavior="preserve-pixel-size"
      collapsible
      defaultSize={layout.sidebarWidth}
      minSize={layoutWidthBounds.sidebarWidth.min}
      maxSize={layoutWidthBounds.sidebarWidth.max}
    >
      <div ref={sidebarSlot} className="sidebar-slot" hidden={!showSidebar}>
        {sidebar}
      </div>
    </Panel>
  );
  const center = (
    <Panel key="content" id="content" minSize={0}>
      <div className="workbench-center" data-workbench-content="" inert={drawer}>
        <div className="conversation-view" hidden={activity !== 'conversation'}>
          {children}
        </div>
        {activity === 'reviews' && (
          <section className="alternate-view">
            <p>{labels.reviewsUnavailable}</p>
          </section>
        )}
      </div>
    </Panel>
  );

  return (
    <div
      className={right ? 'workspace sidebar-right' : 'workspace'}
      style={layoutStyle}
      data-activity={activity}
    >
      <header className="main-header" inert={drawer} aria-hidden={drawer}>
        <div className="identity">
          <BrandMark /> <span>omuvo</span>
        </div>
        {activity === 'conversation' && (
          <IconButton
            ref={sidebarToggle}
            aria-label={showSidebar ? '收起侧栏' : '展开侧栏'}
            aria-expanded={showSidebar}
            aria-controls="sessions"
            onClick={() => setOpen(!open)}
          >
            <PanelLeftOpen size={16} />
          </IconButton>
        )}
        <div className="header-title">
          {activity === 'conversation' ? heading : <h1>{labels.reviews}</h1>}
        </div>
        <Button
          className="command-trigger"
          aria-label={labels.commands}
          aria-haspopup="dialog"
          onClick={() => setPalette(true)}
        >
          <Search size={14} />
          <span>{labels.commands}</span>
          <kbd>⌘K</kbd>
        </Button>
        {activity === 'conversation' && headerActions}
      </header>
      <nav
        className="activity-rail"
        aria-label={labels.navigation}
        hidden={narrow && !drawer && activity === 'conversation'}
      >
        <IconButton
          aria-label={labels.conversation}
          title={labels.conversation}
          aria-current={activity === 'conversation' ? 'page' : undefined}
          onClick={conversation}
        >
          <MessageSquare size={18} />
        </IconButton>
        {layout.showReviews && (
          <IconButton
            aria-label={labels.reviews}
            title={labels.reviews}
            aria-current={activity === 'reviews' ? 'page' : undefined}
            onClick={() => setActivity('reviews')}
          >
            <GitPullRequest size={18} />
          </IconButton>
        )}
        {layout.showLibrary && (
          <IconButton aria-label={labels.library} title={labels.library} onClick={library}>
            <FolderOpen size={18} />
          </IconButton>
        )}
        <IconButton
          className="activity-layout"
          aria-label={labels.layout}
          title={labels.layout}
          onClick={() => settings.current?.showModal()}
        >
          <Settings size={18} />
        </IconButton>
      </nav>
      <Group
        className="workbench-panels"
        elementRef={group}
        orientation="horizontal"
        onLayoutChanged={(sizes, meta) => {
          if (!docked || !meta.isUserInteraction || !group.current || !separator.current) return;
          if (sizes.sessions === 0) {
            setOpen(false);
            return;
          }
          const available = group.current.clientWidth - separator.current.offsetWidth;
          resizeWidth('sidebarWidth', (available * sizes.sessions) / 100);
        }}
      >
        {right ? center : side}
        {docked && (
          <Separator
            key="divider"
            elementRef={separator}
            aria-label={labels.width}
            className="sidebar-resizer"
          />
        )}
        {right ? side : center}
      </Group>
      {drawer && (
        <Button
          className="sidebar-backdrop"
          aria-label={labels.close + ' ' + labels.sidebar}
          onClick={() => {
            returnFocus.current = true;
            setOpen(false);
          }}
        />
      )}
      <footer className="workbench-status" aria-label={labels.status} inert={drawer}>
        <span role="status" data-runtime-state={runtimeState}>
          <StatusPill
            tone={
              statusClass === 'failed' ? 'error' : statusClass === 'online' ? 'success' : 'warning'
            }
          >
            {label}
          </StatusPill>
        </span>
        {onRetry && (
          <IconButton title="重试连接" aria-label="重试连接" onClick={onRetry}>
            <RefreshCw size={13} />
          </IconButton>
        )}
        <div className="status-agent">
          <span>
            <Terminal size={13} /> {labels.agent} · {agentName}
          </span>
          {layout.showQuota && (
            <Button onClick={() => quota.current?.showModal()}>{labels.quota}</Button>
          )}
          {modelStatus && (
            <span data-model-status="" title={modelStatus + ' · ' + labels.modelSource}>
              {modelStatus}
            </span>
          )}
        </div>
      </footer>
      {palette && (
        <CommandPalette
          sessions={sessions}
          onClose={() => setPalette(false)}
          onSelect={(id) => {
            conversation();
            onSelect(id);
          }}
          commands={[
            {
              label: translate('session.new'),
              run: () => {
                conversation();
                onNew();
              },
            },
            {
              label: showSidebar ? '收起侧栏' : '展开侧栏',
              run: () => {
                setActivity('conversation');
                setOpen(!showSidebar);
              },
            },
            { label: labels.layout, run: () => settings.current?.showModal() },
            { label: labels.conversation, run: conversation },
            ...(layout.showLibrary ? [{ label: labels.library, run: library }] : []),
            ...(layout.showReviews
              ? [{ label: labels.reviews, run: () => setActivity('reviews') }]
              : []),
          ]}
        />
      )}
      <dialog ref={settings} className="workbench-dialog" aria-label={labels.layout}>
        <header className="workbench-dialog-header">
          <h2>{labels.layout}</h2>
          <form method="dialog">
            <IconButton type="submit" aria-label={labels.close}>
              <X size={17} />
            </IconButton>
          </form>
        </header>
        <div className="layout-controls">
          <ThemeSettings />
          <div className="shortcut-options">
            <span>{labels.sendShortcut}</span>
            <SegmentedTabs
              aria-label={labels.sendShortcut}
              value={sendShortcut}
              options={[
                { value: 'enter', label: labels.sendWithEnter },
                { value: 'modifier-enter', label: labels.sendWithModifier },
              ]}
              onValueChange={(value) =>
                setSendShortcut(value === 'modifier-enter' ? 'modifier-enter' : 'enter')
              }
            />
          </div>
          <label>
            {labels.sidebar}
            <Switch aria-label={labels.sidebar} checked={open} onCheckedChange={setOpen} />
          </label>
          <label>
            {labels.width}
            <Input
              type="range"
              min={layoutWidthBounds.sidebarWidth.min}
              max={layoutWidthBounds.sidebarWidth.max}
              step={1}
              value={layout.sidebarWidth}
              onChange={(event) => resizeWidth('sidebarWidth', event.target.valueAsNumber)}
            />
          </label>
          <label>
            {labels.readingWidth}
            <Input
              type="range"
              min={layoutWidthBounds.readingWidth.min}
              max={layoutWidthBounds.readingWidth.max}
              step={20}
              value={layout.readingWidth}
              onChange={(event) => resizeWidth('readingWidth', event.target.valueAsNumber)}
            />
          </label>
          <div className="layout-choice">
            {labels.sidebarPosition}
            <SegmentedTabs
              aria-label={labels.sidebarPosition}
              value={layout.sidebarPosition}
              options={[
                { value: 'left', label: labels.left },
                { value: 'right', label: labels.right },
              ]}
              onValueChange={(value) =>
                setLayout((previous) => ({
                  ...previous,
                  sidebarPosition: value === 'right' ? 'right' : 'left',
                }))
              }
            />
          </div>
          {(['showReviews', 'showLibrary', 'showQuota'] as const).map((option) => (
            <label key={option}>
              {labels[option]}
              <Switch
                aria-label={labels[option]}
                checked={layout[option]}
                onCheckedChange={(checked) => {
                  setLayout((previous) => ({ ...previous, [option]: checked }));
                  if (option === 'showReviews' && !checked) setActivity('conversation');
                }}
              />
            </label>
          ))}
          <Button
            onClick={() => {
              setLayout(defaultLayout);
              setSendShortcut('enter');
              setOpen(!narrow);
            }}
          >
            {labels.reset}
          </Button>
        </div>
        {continuitySettings}
      </dialog>
      <dialog
        ref={quota}
        className="workbench-dialog"
        aria-label={agentName + ' · ' + labels.quotaDetails}
      >
        <header className="workbench-dialog-header">
          <h2>
            {agentName} · {labels.quotaDetails}
          </h2>
          <form method="dialog">
            <IconButton type="submit" aria-label={labels.close}>
              <X size={17} />
            </IconButton>
          </form>
        </header>
        <p>{labels.quotaUnavailable}</p>
      </dialog>
    </div>
  );
}
