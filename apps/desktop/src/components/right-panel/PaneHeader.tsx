import type { ReactNode } from "react";

export function PaneHeader({ title, subtitle, actions }: { title: string; subtitle?: ReactNode; actions?: ReactNode }) {
  return (
    <div className="pane-header">
      <div className="pane-title">
        <h3>{title}</h3>
        {subtitle && <span className="muted small">{subtitle}</span>}
      </div>
      {actions && <div className="pane-actions">{actions}</div>}
    </div>
  );
}
