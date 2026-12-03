import { STATUS_LABEL, type ActivityStatus } from "../../lib/activity";
import { Icon } from "../common/Icon";

/** Indicador de atividade do agente numa worktree. */
export function StatusIcon({ status }: { status: ActivityStatus }) {
  const label = STATUS_LABEL[status];
  if (status === "idle") return null;
  return (
    <span className={`status status-${status}`} title={label} role="img" aria-label={label}>
      {status === "attention" && <Icon name="alert" size={12} />}
      {status === "done" && <Icon name="check" size={12} />}
      {status === "background" && <Icon name="layers" size={12} />}
      {status === "working" && <span className="spinner" />}
    </span>
  );
}
