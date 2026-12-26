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
      {options.map((value) => (
        <label key={value} className="cursor-pointer">
          <input
            type="radio"
            name="theme"
            value={value}
            checked={value === current}
            onChange={() => appearance.set(value)}
          />
          {labels[value]}
        </label>
      ))}
    </fieldset>
  );
}
