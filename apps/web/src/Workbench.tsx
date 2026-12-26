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
    if (drawer) returnFocus.current = true;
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
      <div ref={sidebarSlot} data-sidebar-slot="" className="h-full" hidden={!showSidebar}>
        {sidebar}
      </div>
    </Panel>
  );
  const center = (
    <Panel key="content" id="content" minSize={0}>
      <div className="h-full" data-workbench-content="" inert={drawer}>
        <div className="h-full" hidden={activity !== 'conversation'}>
          {children}
        </div>
        {activity === 'reviews' && (
          <section className="h-full p-6 text-[13px] text-secondary">
            <p>{labels.reviewsUnavailable}</p>
          </section>
        )}
      </div>
    </Panel>
  );

  return (
    <div
      className="workspace relative isolate grid h-dvh w-full grid-cols-[var(--rail-width)_minmax(0,1fr)] grid-rows-[var(--topbar-height)_minmax(0,1fr)_calc(var(--statusbar-height)+env(safe-area-inset-bottom))] overflow-hidden bg-chrome max-[681px]:grid-cols-1"
      data-sidebar-position={layout.sidebarPosition}
      style={layoutStyle}
      data-activity={activity}
    >
      <header
        className="col-span-full flex min-w-0 items-center gap-2 px-2.5 max-[681px]:gap-1 max-[681px]:px-1.5"
        inert={drawer}
        aria-hidden={drawer}
      >
        <div className="mr-2 flex flex-none items-center gap-2 text-sm font-semibold tracking-tight max-[681px]:mr-0">
          <BrandMark /> <span className="max-[681px]:hidden">omuvo</span>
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
        <div className="flex min-w-0 flex-1 items-center gap-2 [&_h1]:m-0 [&_h1]:truncate [&_h1]:text-[13px] [&_h1]:font-medium">
          {activity === 'conversation' ? heading : <h1>{labels.reviews}</h1>}
        </div>
        <Button
          className="min-h-[26px] shrink-0 py-0 text-xs whitespace-nowrap text-secondary"
          aria-label={labels.commands}
          aria-haspopup="dialog"
          onClick={() => setPalette(true)}
        >
          <Search size={14} />
          <span className="max-[681px]:hidden">{labels.commands}</span>
          <kbd className="ml-3 font-code text-[11px] text-muted max-[681px]:hidden">⌘K</kbd>
        </Button>
        {activity === 'conversation' && headerActions}
      </header>
      <nav
        className="col-start-1 row-start-2 z-30 flex w-(--rail-width) flex-col items-center gap-1 bg-chrome py-1.5 [&[hidden]]:hidden"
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
          className="mt-auto"
          aria-label={labels.layout}
          title={labels.layout}
          onClick={() => settings.current?.showModal()}
        >
          <Settings size={18} />
        </IconButton>
      </nav>
      <Group
        data-panels=""
        className="col-start-2 row-start-2 min-h-0 min-w-0 bg-canvas max-[681px]:col-start-1"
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
            className="w-0.5 bg-transparent outline-none hover:bg-focus focus-visible:bg-focus data-[separator=hover]:bg-focus data-[separator=active]:bg-focus"
          />
        )}
        {right ? side : center}
      </Group>
      {drawer && (
        <Button
          className="fixed inset-x-0 top-(--topbar-height) bottom-[calc(var(--statusbar-height)+env(safe-area-inset-bottom))] z-20 rounded-none bg-chrome/65 enabled:hover:bg-chrome/65"
          aria-label={labels.close + ' ' + labels.sidebar}
          onClick={() => {
            returnFocus.current = true;
            setOpen(false);
          }}
        />
      )}
      <footer
        className="col-span-full row-start-3 flex min-w-0 items-center gap-2 px-2.5 pb-[env(safe-area-inset-bottom)] font-code text-[11px] whitespace-nowrap text-secondary tabular-nums max-[681px]:gap-1"
        aria-label={labels.status}
        inert={drawer}
      >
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
        <div className="ml-auto flex min-w-0 items-center gap-2 overflow-hidden max-[681px]:gap-1">
          <span className="flex shrink-0 items-center gap-1">
            <Terminal size={13} /> {labels.agent} · {agentName}
          </span>
          {layout.showQuota && (
            <Button onClick={() => quota.current?.showModal()}>{labels.quota}</Button>
          )}
          {modelStatus && (
            <span
              className="truncate"
              data-model-status=""
              title={modelStatus + ' · ' + labels.modelSource}
            >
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
      <dialog
        ref={settings}
        className="omu-surface w-[430px] border-none p-4"
        aria-label={labels.layout}
      >
        <header className="flex items-center justify-between gap-2">
          <h2 className="m-0 text-sm">{labels.layout}</h2>
          <form method="dialog">
            <IconButton type="submit" aria-label={labels.close}>
              <X size={17} />
            </IconButton>
          </form>
        </header>
        <div className="my-4 grid min-w-0 grid-cols-1 gap-3 [&_input]:max-w-1/2 [&_input]:accent-primary [&_label]:flex [&_label]:items-center [&_label]:justify-between [&_.omu-tabs]:max-w-full [&_.omu-tabs]:flex-wrap">
          <ThemeSettings />
          <div className="grid gap-1.5 [&_.omu-tabs]:grid [&_button]:justify-start [&_button]:text-left">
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
          <div className="flex flex-wrap items-center justify-between gap-2">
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
        className="omu-surface w-[430px] border-none p-4"
        aria-label={agentName + ' · ' + labels.quotaDetails}
      >
        <header className="flex items-center justify-between gap-2">
          <h2 className="m-0 text-sm">
            {agentName} · {labels.quotaDetails}
          </h2>
          <form method="dialog">
            <IconButton type="submit" aria-label={labels.close}>
              <X size={17} />
            </IconButton>
          </form>
        </header>
        <p className="text-secondary">{labels.quotaUnavailable}</p>
      </dialog>
    </div>
  );
}
