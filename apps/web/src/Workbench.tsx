import {
  useEffect,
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
  SlidersHorizontal,
  Terminal,
  X,
} from 'lucide-react';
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
  const drag = useRef<{ origin: number; width: number } | null>(null);
  const layoutStyle = {
    '--sidebar-width': layout.sidebarWidth + 'px',
    '--content-width': layout.readingWidth + 'px',
  } as CSSProperties;
  const showSidebar = open && activity === 'conversation';
  const right = layout.sidebarPosition === 'right';

  function resizeWidth(key: LayoutWidth, width: number) {
    setLayout((previous) => ({
      ...previous,
      [key]: normalizeLayoutWidth(key, width),
    }));
  }

  return (
    <div
      className={['workspace', showSidebar ? '' : 'sidebar-closed', right ? 'sidebar-right' : '']
        .filter(Boolean)
        .join(' ')}
      style={layoutStyle}
      data-activity={activity}
    >
      <nav
        className={`activity-rail ${showSidebar ? 'rail-open' : ''}`}
        aria-label={labels.navigation}
      >
        <button
          type="button"
          aria-current={activity === 'conversation' ? 'page' : undefined}
          onClick={() => {
            setActivity('conversation');
            if (narrow) setOpen(false);
          }}
        >
          <MessageSquare size={17} /> {labels.conversation}
        </button>
        {layout.showReviews && (
          <button
            type="button"
            aria-current={activity === 'reviews' ? 'page' : undefined}
            onClick={() => setActivity('reviews')}
          >
            <GitPullRequest size={17} /> {labels.reviews}
          </button>
        )}
        {layout.showLibrary && (
          <button
            type="button"
            onClick={() => {
              setActivity('conversation');
              if (narrow) setOpen(false);
              onMemory();
            }}
          >
            <FolderOpen size={17} /> {labels.library}
          </button>
        )}
        <button
          className="activity-layout"
          type="button"
          aria-label={labels.layout}
          title={labels.layout}
          onClick={() => settings.current?.showModal()}
        >
          <SlidersHorizontal size={17} />
        </button>
      </nav>
      <div className="sidebar-slot" hidden={activity !== 'conversation'}>
        {sidebar}
      </div>
      {showSidebar && (
        <>
          <input
            className="sidebar-resizer"
            type="range"
            aria-label={labels.width}
            min={layoutWidthBounds.sidebarWidth.min}
            max={layoutWidthBounds.sidebarWidth.max}
            step={1}
            value={layout.sidebarWidth}
            onChange={(event) => resizeWidth('sidebarWidth', event.target.valueAsNumber)}
            onPointerDown={(event) => {
              event.preventDefault();
              event.currentTarget.focus();
              event.currentTarget.setPointerCapture(event.pointerId);
              drag.current = { origin: event.clientX, width: layout.sidebarWidth };
            }}
            onPointerMove={(event) => {
              if (drag.current) {
                const delta = (event.clientX - drag.current.origin) * (right ? -1 : 1);
                resizeWidth('sidebarWidth', drag.current.width + delta);
              }
            }}
            onLostPointerCapture={() => {
              drag.current = null;
            }}
          />
          <button
            type="button"
            className="sidebar-backdrop"
            aria-label={labels.close + ' ' + labels.sidebar}
            onClick={() => setOpen(false)}
          />
        </>
      )}
      <div className="workbench-center" inert={narrow && showSidebar}>
        <div className="conversation-view" hidden={activity !== 'conversation'}>
          {children}
        </div>
        {activity === 'reviews' && (
          <section className="alternate-view">
            <header className="main-header">
              <h1>{labels.reviews}</h1>
            </header>
            <p>{labels.reviewsUnavailable}</p>
          </section>
        )}
      </div>
      <footer className="workbench-status" aria-label={labels.status}>
        <span
          role="status"
          data-runtime-state={runtimeState}
          className={['status-pill', statusClass].join(' ')}
        >
          {label}
        </span>
        {onRetry && (
          <button
            type="button"
            className="icon-button status-retry"
            title="重试连接"
            aria-label="重试连接"
            onClick={onRetry}
          >
            <RefreshCw size={13} />
          </button>
        )}
        <div className="status-agent">
          <span>
            <Terminal size={13} /> {labels.agent} · {agentName}
          </span>
          {layout.showQuota && (
            <button type="button" onClick={() => quota.current?.showModal()}>
              {labels.quota}
            </button>
          )}
          {modelStatus && (
            <span className="status-model" title={modelStatus + ' · ' + labels.modelSource}>
              {modelStatus}
            </span>
          )}
        </div>
      </footer>
      <dialog ref={settings} className="workbench-dialog" aria-label={labels.layout}>
        <header className="workbench-dialog-header">
          <h2>{labels.layout}</h2>
          <form method="dialog">
            <button className="icon-button" aria-label={labels.close}>
              <X size={17} />
            </button>
          </form>
        </header>
        <div className="layout-controls">
          <ThemeSettings />
          <label>
            {labels.sendShortcut}
            <select
              value={sendShortcut}
              onChange={(event) =>
                setSendShortcut(
                  event.target.value === 'modifier-enter' ? 'modifier-enter' : 'enter',
                )
              }
            >
              <option value="enter">{labels.sendWithEnter}</option>
              <option value="modifier-enter">{labels.sendWithModifier}</option>
            </select>
          </label>
          <label>
            {labels.sidebar}
            <input
              type="checkbox"
              checked={open}
              onChange={(event) => setOpen(event.target.checked)}
            />
          </label>
          <label>
            {labels.width}
            <input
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
            <input
              type="range"
              min={layoutWidthBounds.readingWidth.min}
              max={layoutWidthBounds.readingWidth.max}
              step={20}
              value={layout.readingWidth}
              onChange={(event) => resizeWidth('readingWidth', event.target.valueAsNumber)}
            />
          </label>
          <label>
            {labels.sidebarPosition}
            <select
              value={layout.sidebarPosition}
              onChange={(event) => {
                const sidebarPosition = event.target.value === 'right' ? 'right' : 'left';
                setLayout((previous) => ({ ...previous, sidebarPosition }));
              }}
            >
              <option value="left">{labels.left}</option>
              <option value="right">{labels.right}</option>
            </select>
          </label>
          {(['showReviews', 'showLibrary', 'showQuota'] as const).map((option) => (
            <label key={option}>
              {labels[option]}
              <input
                type="checkbox"
                checked={layout[option]}
                onChange={(event) => {
                  const checked = event.target.checked;
                  setLayout((previous) => ({ ...previous, [option]: checked }));
                  if (option === 'showReviews' && !checked) setActivity('conversation');
                }}
              />
            </label>
          ))}
          <button
            type="button"
            className="workbench-button"
            onClick={() => {
              setLayout(defaultLayout);
              setSendShortcut('enter');
              setOpen(!narrow);
            }}
          >
            {labels.reset}
          </button>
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
            <button className="icon-button" aria-label={labels.close}>
              <X size={17} />
            </button>
          </form>
        </header>
        <p>{labels.quotaUnavailable}</p>
      </dialog>
    </div>
  );
}
