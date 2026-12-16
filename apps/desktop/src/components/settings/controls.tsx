import { useEffect, useId, useState, type ReactNode } from "react";

export function Group({ title, hint, children }: { title?: string; hint?: ReactNode; children: ReactNode }) {
  const id = useId();
  return (
    <section className="set-group" aria-labelledby={title ? id : undefined}>
      {title && <h3 id={id}>{title}</h3>}
      {hint && <p className="set-group-hint">{hint}</p>}
      <div className="set-rows">{children}</div>
    </section>
  );
}

/** Linha com nome e explicação à esquerda e o controle à direita. */
export function Row({ title, hint, error, children }: { title: ReactNode; hint?: ReactNode; error?: string | null; children?: ReactNode }) {
  return (
    <div className="set-row">
      <div className="set-row-text">
        <span className="set-row-title">{title}</span>
        {hint && <span className="set-row-hint">{hint}</span>}
        {error && <span className="set-row-error" role="alert">{error}</span>}
      </div>
      {children && <div className="set-row-control">{children}</div>}
    </div>
  );
}

export function SelectRow<T extends string>({ title, hint, value, options, onChange }: {
  title: string; hint?: string; value: T; options: { value: T; label: string }[]; onChange: (v: T) => void;
}) {
  return (
    <Row title={title} hint={hint}>
      <select aria-label={title} value={value} onChange={(e) => onChange(e.target.value as T)}>
        {options.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
      </select>
    </Row>
  );
}

export function SwitchRow({ title, hint, value, onChange }: { title: string; hint?: string; value: boolean; onChange: (v: boolean) => void }) {
  return (
    <Row title={title} hint={hint}>
      <button type="button" role="switch" aria-checked={value} aria-label={title} className="switch" onClick={() => onChange(!value)}><i /></button>
    </Row>
  );
}

/** O texto digitado só vira valor quando está na faixa. */
export function NumberRow({ title, hint, value, range: [min, max], step = 1, unit, onChange }: {
  title: string; hint?: string; value: number; range: readonly [number, number]; step?: number; unit: string; onChange: (v: number) => void;
}) {
  const [text, setText] = useState(String(value));
  useEffect(() => setText((t) => (Number(t) === value ? t : String(value))), [value]);
  const valid = (t: string) => t.trim() !== "" && Number(t) >= min && Number(t) <= max;
  const bad = !valid(text);
  return (
    <Row title={title} hint={hint} error={bad ? `Use um valor de ${min.toLocaleString("pt-BR")} a ${max.toLocaleString("pt-BR")}.` : null}>
      <input
        type="number" className="set-number" aria-label={title} aria-invalid={bad} min={min} max={max} step={step} value={text}
        onChange={(e) => { setText(e.target.value); if (valid(e.target.value)) onChange(Number(e.target.value)); }}
        onBlur={() => { if (bad) setText(String(value)); }}
      />
      <span className="muted small">{unit}</span>
    </Row>
  );
}
