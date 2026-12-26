import { useId, type ComponentProps, type ReactElement, type ReactNode } from 'react';
import * as D from '@radix-ui/react-dialog';
import * as Menu from '@radix-ui/react-dropdown-menu';
import * as P from '@radix-ui/react-popover';
import * as Scroll from '@radix-ui/react-scroll-area';
import * as S from '@radix-ui/react-select';
import * as Toggle from '@radix-ui/react-switch';
import * as Tabs from '@radix-ui/react-tabs';
import * as Tip from '@radix-ui/react-tooltip';

type Named = { 'aria-label': string };
type Content = { children: ReactNode };
type Triggered = Content & { trigger: ReactElement };

export function Button({ className = '', ...props }: ComponentProps<'button'>) {
  return <button type="button" className={`omu-button ${className}`} {...props} />;
}
export function IconButton({ className = '', ...props }: ComponentProps<'button'> & Named) {
  return <Button className={`omu-icon ${className}`} {...props} />;
}
export function Input({ className = '', ...props }: Omit<ComponentProps<'input'>, 'children'>) {
  return <input className={`omu-input ${className}`} {...props} />;
}
export function Badge({ className = '', ...props }: ComponentProps<'span'>) {
  return <span className={`omu-badge ${className}`} {...props} />;
}
export function ContextChip({ className = '', ...props }: ComponentProps<'span'>) {
  return <span className={`omu-chip ${className}`} {...props} />;
}
export function Switch(
  props: Named & {
    checked: boolean;
    onCheckedChange: (checked: boolean) => void;
    disabled?: boolean;
  },
) {
  return (
    <Toggle.Root className="omu-switch" {...props}>
      <Toggle.Thumb className="omu-thumb" />
    </Toggle.Root>
  );
}

type Choices = Named & {
  value: string;
  onValueChange: (value: string) => void;
  options: readonly { value: string; label: string; disabled?: boolean }[];
  disabled?: boolean;
};

export function Select({ value, onValueChange, options, disabled, 'aria-label': label }: Choices) {
  return (
    <S.Root value={value} onValueChange={onValueChange} disabled={disabled || !options.length}>
      <S.Trigger className="omu-button omu-select" aria-label={label}>
        <S.Value placeholder="—" />
        <S.Icon />
      </S.Trigger>
      <S.Portal>
        <S.Content className="omu-surface" position="popper" sideOffset={4}>
          <S.Viewport>
            {options.map((item) => (
              <S.Item
                key={item.value}
                className="omu-item"
                value={item.value}
                disabled={item.disabled}
              >
                <S.ItemText>{item.label}</S.ItemText>
                <S.ItemIndicator>✓</S.ItemIndicator>
              </S.Item>
            ))}
          </S.Viewport>
        </S.Content>
      </S.Portal>
    </S.Root>
  );
}

export function SegmentedTabs({
  value,
  onValueChange,
  options,
  disabled,
  'aria-label': label,
}: Choices) {
  return (
    <Tabs.Root value={value} onValueChange={onValueChange}>
      <Tabs.List className="omu-tabs" aria-label={label}>
        {options.map((item) => (
          <Tabs.Trigger
            key={item.value}
            className="omu-button"
            value={item.value}
            disabled={disabled || item.disabled}
            aria-controls={undefined}
          >
            {item.label}
          </Tabs.Trigger>
        ))}
      </Tabs.List>
    </Tabs.Root>
  );
}

export function DropdownMenu({
  trigger,
  items,
}: {
  trigger: ReactElement;
  items: readonly { label: string; onSelect: () => void; disabled?: boolean }[];
}) {
  return (
    <Menu.Root>
      <Menu.Trigger asChild disabled={!items.length}>
        {trigger}
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content className="omu-surface" sideOffset={4}>
          {items.map((item) => (
            <Menu.Item
              key={item.label}
              className="omu-item"
              disabled={item.disabled}
              onSelect={() => item.onSelect()}
            >
              {item.label}
            </Menu.Item>
          ))}
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  );
}

export function Dialog({ trigger, title, children }: Triggered & { title: string }) {
  return (
    <D.Root>
      <D.Trigger asChild>{trigger}</D.Trigger>
      <D.Portal>
        <D.Overlay className="omu-overlay" />
        <D.Content className="omu-surface omu-dialog" aria-describedby={undefined}>
          <header>
            <D.Title>{title}</D.Title>
            <D.Close asChild>
              <IconButton aria-label="Close">×</IconButton>
            </D.Close>
          </header>
          {children}
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}
export function Popover({ trigger, children }: Triggered) {
  const generatedId = useId();
  const triggerId = (trigger.props as { id?: string }).id ?? generatedId;
  return (
    <P.Root>
      <P.Trigger asChild id={triggerId}>
        {trigger}
      </P.Trigger>
      <P.Portal>
        <P.Content className="omu-surface omu-popover" sideOffset={4} aria-labelledby={triggerId}>
          {children}
        </P.Content>
      </P.Portal>
    </P.Root>
  );
}
export function Tooltip({ content, children }: { content: string; children: ReactElement }) {
  return (
    <Tip.Provider>
      <Tip.Root>
        <Tip.Trigger asChild>{children}</Tip.Trigger>
        <Tip.Portal>
          <Tip.Content className="omu-surface omu-tip" sideOffset={4}>
            {content}
          </Tip.Content>
        </Tip.Portal>
      </Tip.Root>
    </Tip.Provider>
  );
}

export function TreeRow({
  selected = false,
  children,
  ...props
}: Content & {
  selected?: boolean;
  onClick?: ComponentProps<'button'>['onClick'];
  disabled?: boolean;
}) {
  return (
    <Button className="omu-tree" aria-pressed={selected} {...props}>
      <span className="omu-dot" aria-hidden="true" />
      <span className="omu-title">{children}</span>
    </Button>
  );
}
export function StatusPill({
  children,
  tone = 'neutral',
}: Content & { tone?: 'neutral' | 'success' | 'warning' | 'error' }) {
  return (
    <span className="omu-status" data-tone={tone}>
      <span className="omu-dot" aria-hidden="true" />
      {children}
    </span>
  );
}
export function ContextRing({
  value,
  'aria-label': label = 'Context',
}: {
  value?: number;
  'aria-label'?: string;
}) {
  const percent =
    typeof value === 'number' && Number.isFinite(value)
      ? Math.min(100, Math.max(0, value))
      : undefined;
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 14 14"
      role="progressbar"
      aria-label={label}
      aria-valuenow={percent}
      aria-valuemin={0}
      aria-valuemax={100}
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
    >
      <circle
        cx="7"
        cy="7"
        r="6"
        opacity={percent === undefined ? 1 : 0.25}
        strokeDasharray={percent === undefined ? '2 2' : undefined}
      />
      {percent !== undefined && (
        <circle
          cx="7"
          cy="7"
          r="6"
          pathLength="100"
          strokeDasharray={`${percent} 100`}
          transform="rotate(-90 7 7)"
        />
      )}
    </svg>
  );
}

export function ScrollArea({ children, className = '' }: Content & { className?: string }) {
  return (
    <Scroll.Root className={`omu-scroll ${className}`}>
      <Scroll.Viewport className="omu-viewport" tabIndex={0}>
        {children}
      </Scroll.Viewport>
      <Scroll.Scrollbar orientation="vertical" className="omu-scrollbar">
        <Scroll.Thumb className="omu-scroll-thumb" />
      </Scroll.Scrollbar>
    </Scroll.Root>
  );
}
