import { type FormEvent, useId, useState } from 'react';
import { CircleHelp, ShieldQuestion } from 'lucide-react';
import type { Interaction, InteractionResponse, Question } from '@omuvo/protocol';

function PromptQuestion({
  question,
  value,
  onChange,
}: {
  question: Question;
  value?: string;
  onChange: (value: string) => void;
}) {
  const options = question.options || [];
  const selected = value && options.some((option) => option.label === value);
  const allowOther = question.isOther || options.length === 0;
  const [custom, setCustom] = useState(allowOther && Boolean(value) && !selected);
  const group = useId();

  return (
    <fieldset>
      <legend>{question.question || question.header}</legend>
      {options.map((option) => (
        <label key={option.label} className="request-option">
          <input
            type="radio"
            name={group}
            checked={!custom && value === option.label}
            onChange={() => {
              setCustom(false);
              onChange(option.label);
            }}
          />
          <span>
            {option.label}
            {option.description && <small>{option.description}</small>}
          </span>
        </label>
      ))}
      {allowOther && options.length > 0 && (
        <label className="request-option">
          <input
            type="radio"
            name={group}
            checked={custom}
            onChange={() => {
              setCustom(true);
              onChange('');
            }}
          />
          其他
        </label>
      )}
      {(custom || options.length === 0) && (
        <input
          className="request-text"
          aria-label={question.header || question.question}
          type={question.isSecret ? 'password' : 'text'}
          value={value || ''}
          onChange={(event) => onChange(event.target.value)}
          required
        />
      )}
    </fieldset>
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
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const questions = request.questions ?? [];
  const approval = request.kind === 'approval';
  const Icon = approval ? ShieldQuestion : CircleHelp;

  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy || questions.length === 0) return;
    const response: Array<[string, string[]]> = [];
    for (const { id } of questions) {
      const value = answers[id];
      if (!value?.trim()) return;
      response.push([id, [value]]);
    }
    onRespond({ requestId: request.id, answers: Object.fromEntries(response) });
  }

  return (
    <section className="request-card" aria-label={approval ? '权限审批' : 'Codex 提问'}>
      <h2>
        <Icon size={17} /> {request.title || (approval ? '权限审批' : 'Codex 提问')}
      </h2>
      {request.reason && <p>{request.reason}</p>}
      {approval ? (
        <div className="request-actions">
          <button
            type="button"
            disabled={busy}
            onClick={() => onRespond({ requestId: request.id, decision: 'cancel' })}
          >
            取消
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => onRespond({ requestId: request.id, decision: 'decline' })}
          >
            拒绝
          </button>
          <button
            type="button"
            disabled={busy}
            className="primary-action"
            onClick={() => onRespond({ requestId: request.id, decision: 'accept' })}
          >
            允许此次操作
          </button>
        </div>
      ) : (
        <form onSubmit={submit}>
          {questions.map((question) => (
            <PromptQuestion
              key={question.id}
              question={question}
              value={answers[question.id]}
              onChange={(value) => setAnswers((current) => ({ ...current, [question.id]: value }))}
            />
          ))}
          <div className="request-actions">
            <button
              type="submit"
              className="primary-action"
              disabled={
                busy ||
                !questions.length ||
                questions.some((question) => !answers[question.id]?.trim())
              }
            >
              提交回答
            </button>
          </div>
        </form>
      )}
    </section>
  );
}
