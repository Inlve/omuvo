import './brand.css';

export {
  Badge,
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
} from './primitives.tsx';

export function BrandMark({ className = '' }: { className?: string }) {
  return (
    <span className={`brand-mark ${className}`} aria-hidden="true">
      <span />
      <span />
      <span />
      <span />
    </span>
  );
}

export function SignalArt() {
  return (
    <div className="signal-art" aria-hidden="true">
      <div className="signal-grid" />
      <div className="signal-orbit orbit-wide" />
      <div className="signal-orbit orbit-inner" />
      <div className="signal-orbit orbit-inclined" />
      <span className="signal-point point-a" />
      <span className="signal-point point-b" />
      <span className="signal-point point-c" />
      <span className="signal-plus">+</span>
      <div className="signal-core">
        <BrandMark />
      </div>
    </div>
  );
}
