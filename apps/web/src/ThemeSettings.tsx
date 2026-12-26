import { SegmentedTabs } from '@omuvo/ui';
import { useSyncExternalStore } from 'react';
import { workbenchLabels as labels } from './workbenchLabels';

const options = ['dark', 'light', 'system'] as const;
type Preference = (typeof options)[number];

declare global {
  interface Window {
    omuvoAppearance: {
      current(): Preference;
      subscribe(listener: () => void): () => void;
      set(value: Preference): void;
    };
  }
}

export function ThemeSettings() {
  const appearance = window.omuvoAppearance;
  const current = useSyncExternalStore(appearance.subscribe, appearance.current);
  return (
    <fieldset className="m-0 flex flex-wrap gap-3 rounded-md border border-solid border-default px-3 py-2 text-primary">
      <legend>{labels.theme}</legend>
      <SegmentedTabs
        aria-label={labels.theme}
        value={current}
        options={options.map((value) => ({ value, label: labels[value] }))}
        onValueChange={(value) => {
          if (value === 'dark' || value === 'light' || value === 'system') appearance.set(value);
        }}
      />
    </fieldset>
  );
}
