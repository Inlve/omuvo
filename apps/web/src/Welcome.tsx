import { Braces, ClipboardList, ScanSearch } from 'lucide-react';
import { Button } from '@omuvo/ui';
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
    <section
      className="mx-auto mt-auto w-full max-w-(--content-width) px-4 pt-6 text-center"
      aria-label={translate('welcome.label')}
    >
      <h2 className="my-2 text-[clamp(23px,4vw,33px)] font-bold tracking-tight">
        {translate('welcome.title')}
      </h2>
      {localModelFixture && (
        <p className="m-0 text-sm text-secondary">{labels.localModelWelcome}</p>
      )}
      <div className="mt-5 flex flex-wrap justify-center gap-2">
        {suggestions.map(([Icon, label, prompt]) => (
          <Button
            className="bg-input px-2.5 py-2 text-xs"
            onClick={() => onSuggest(translate(prompt))}
            key={label}
          >
            <Icon size={15} />
            {translate(label)}
          </Button>
        ))}
      </div>
    </section>
  );
}
