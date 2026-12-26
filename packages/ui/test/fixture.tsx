import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import {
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
} from '@omuvo/ui';
import '@omuvo/ui/primitives.css';

const options = [
  { value: 'a', label: 'Alpha' },
  { value: 'b', label: 'Beta', disabled: true },
  { value: 'c', label: 'Charlie' },
];
function Fixture() {
  const [choice, setChoice] = useState('a');
  const [denials, setDenials] = useState(0);
  const deny = () => setDenials((n) => n + 1);
  const choices = { options, value: choice, onValueChange: setChoice };
  return (
    <>
      <Button disabled onClick={deny}>
        Disabled
      </Button>
      <Switch aria-label="Locked" checked={false} onCheckedChange={deny} disabled />
      <Switch aria-label="Denied" checked={false} onCheckedChange={deny} />
      <output>{denials}</output>
      <Select aria-label="Select" {...choices} />
      <SegmentedTabs aria-label="Tabs" {...choices} />
      <DropdownMenu
        trigger={<Button>Menu</Button>}
        items={[
          { label: 'Blocked', disabled: true, onSelect: deny },
          { label: 'Allowed', onSelect: () => setChoice('c') },
        ]}
      />
      <Dialog trigger={<Button>Open</Button>} title="Settings">
        <Input aria-label="Name" />
      </Dialog>
      <Popover trigger={<Button>Details</Button>}>
        <Button>Inside</Button>
      </Popover>
      <Tooltip content="More info">
        <IconButton aria-label="Help">?</IconButton>
      </Tooltip>
      <TreeRow selected>
        <Badge>Agent</Badge>
      </TreeRow>
      <StatusPill tone="warning">Pending</StatusPill>
      <ContextChip>
        {[undefined, NaN, Infinity, -1, 23.5, 101].map((value, i) => (
          <ContextRing key={i} value={value} />
        ))}
      </ContextChip>
      <ScrollArea className="short">
        <div style={{ height: 500 }}>Long</div>
      </ScrollArea>
    </>
  );
}
createRoot(document.body.appendChild(document.createElement('main'))).render(<Fixture />);
