import { type FormEvent, type ReactNode, useId, useState } from 'react';
import { Button, Input } from '@omuvo/ui';
import { workbenchLabels as labels } from './workbenchLabels';
import { CircleHelp, ShieldQuestion } from 'lucide-react';
import type {
  ApprovalDecision,
  Interaction,
  InteractionResponse,
  Question,
} from '@omuvo/protocol/v1';

const approvalActions: readonly { decision: ApprovalDecision; label: string }[] = [
  { decision: 'cancel', label: labels.continueUnknownCancel },
  { decision: 'decline', label: labels.rejectOnce },
  { decision: 'acceptOnce', label: labels.allowOnce },
];

function PromptQuestion({
  question,
  values,
  disabled,
  onChange,
}: {
  question: Question;
  values: string[];
  disabled: boolean;
  onChange: (values: string[]) => void;
}) {
  const group = useId();
  const multiple = question.mode === 'multiple_choice';

  return (
    <fieldset
      className="mx-0 my-3 min-w-0 rounded-md border border-solid border-default px-2 py-1.5"
      disabled={disabled}
    >
      <legend className="px-1 font-semibold">{question.prompt}</legend>
      {question.mode === 'free_text' ? (
        <Input
          className="block w-full"
          aria-label={question.prompt}
          value={values[0] ?? ''}
          onChange={(event) => onChange([event.target.value])}
          required
        />
      ) : (
        question.options.map((option) => (
          <label key={option.value} className="flex cursor-pointer items-start gap-2 py-1">
            <input
              className="accent-primary"
              type={multiple ? 'checkbox' : 'radio'}
              name={group}
              checked={values.includes(option.value)}
              onChange={(event) => {
                if (!multiple) onChange([option.value]);
                else if (event.target.checked) onChange([...values, option.value]);
                else onChange(values.filter((value) => value !== option.value));
              }}
            />
            <span>
              {option.label}
              {option.description && (
                <small className="mt-1 block text-secondary">{option.description}</small>
              )}
            </span>
          </label>
        ))
      )}
    </fieldset>
  );
}

export function UnknownWriteCard({
  uncertain,
  children,
}: {
  uncertain: boolean;
  children: ReactNode;
}) {
  return (
    <div
      className="message-error flex items-start gap-2 rounded-lg border border-solid border-accent-error bg-accent-diff-del-bg p-2 text-[13px] wrap-anywhere text-accent-error data-uncertain:border-accent-pending/30 data-uncertain:bg-accent-pending/10 data-uncertain:text-primary"
      data-uncertain={uncertain || undefined}
      role="alert"
    >
      {children}
    </div>
  );
}

export function RequestCard({
  request,
  busy,
  onRespond,
}: {
  request: Interaction;
  busy: boolean;
  onRespond: (response: InteractionResponse) => void;
}) {
  const [answers, setAnswers] = useState(new Map<string, string[]>());
  const approval = request.kind === 'approval';
  const Icon = approval ? ShieldQuestion : CircleHelp;
  const title = approval ? labels.approvalTitle : labels.questionTitle;
  const values =
    request.kind === 'input'
      ? request.questions.map(({ questionId }) => ({
          questionId,
          values: answers.get(questionId) ?? [],
        }))
      : [];
  const canSubmit =
    !busy &&
    values.length > 0 &&
    values.every((answer) => answer.values.length && answer.values.every((value) => value.trim()));

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (canSubmit) onRespond({ kind: 'input', answers: values });
  }

  return (
    <section
      className="rounded-md border border-l-2 border-solid border-default border-l-focus bg-input p-3 text-[13px] wrap-anywhere data-[request-kind=approval]:border-l-accent-pending"
      data-request-kind={request.kind}
      aria-label={title}
    >
      <h2 className="m-0 flex items-center gap-2 text-sm">
        <Icon size={17} /> {request.title || title}
      </h2>
      {request.reason && <p className="mt-2 mb-0 whitespace-pre-wrap">{request.reason}</p>}
      {request.kind === 'approval' ? (
        <div className="mt-2.5 flex flex-wrap justify-end gap-2">
          {approvalActions
            .filter(({ decision }) => request.allowedDecisions.includes(decision))
            .map(({ decision, label }) => (
              <Button
                key={decision}
                type="button"
                disabled={busy}
                className={decision === 'acceptOnce' ? 'primary-action' : undefined}
                onClick={() => onRespond({ kind: 'approval', decision })}
              >
                {label}
              </Button>
            ))}
        </div>
      ) : (
        <form onSubmit={submit}>
          {request.questions.map((question) => (
            <PromptQuestion
              key={question.questionId}
              question={question}
              values={answers.get(question.questionId) ?? []}
              disabled={busy}
              onChange={(selection) =>
                setAnswers((current) => new Map(current).set(question.questionId, selection))
              }
            />
          ))}
          <div className="mt-2.5 flex flex-wrap justify-end gap-2">
            <Button type="submit" className="primary-action" disabled={!canSubmit}>
              {labels.submitAnswers}
            </Button>
          </div>
        </form>
      )}
    </section>
  );
}
