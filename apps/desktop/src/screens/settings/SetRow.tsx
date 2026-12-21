import type { ReactNode } from "react";

/** One row of a settings list: label and hint on the left, the control on the right. */
export function SetRow({ label, hint, children }: { label: string; hint?: ReactNode; children?: ReactNode }) {
  return (
    <div className="set-row">
      <span className="txt">
        <span className="lbl">{label}</span>
        {hint && <span className="sub pretty">{hint}</span>}
      </span>
      {children}
    </div>
  );
}

export function PageHead({ title, subtitle }: { title: string; subtitle: string }) {
  return (
    <header className="cfg-head">
      <h1 className="h-page">{title}</h1>
      <p className="pretty">{subtitle}</p>
    </header>
  );
}
