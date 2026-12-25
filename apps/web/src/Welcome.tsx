import { Braces, ClipboardList, ScanSearch } from 'lucide-react';
import { SignalArt } from '@omuvo/ui';
import { translate } from './i18n';
import { workbenchLabels as labels } from './workbenchLabels';

const suggestions = [
  [Braces, 'welcome.explain.label', 'welcome.explain.prompt'],
  [ClipboardList, 'welcome.plan.label', 'welcome.plan.prompt'],
  [ScanSearch, 'welcome.debug.label', 'welcome.debug.prompt'],
] as const;

export function Welcome({
  onSuggest,
  localModelFixture,
}: {
  onSuggest: (prompt: string) => void;
  localModelFixture: boolean;
}) {
  return (
    <section className="welcome" aria-label={translate('welcome.label')}>
      <SignalArt />
      <h2>{translate('welcome.title')}</h2>
      <p>{localModelFixture ? labels.localModelWelcome : translate('welcome.description')}</p>
      <div className="suggestions">
        {suggestions.map(([Icon, label, prompt]) => (
          <button type="button" onClick={() => onSuggest(translate(prompt))} key={label}>
            <Icon size={15} />
            {translate(label)}
          </button>
        ))}
      </div>
    </section>
  );
}
