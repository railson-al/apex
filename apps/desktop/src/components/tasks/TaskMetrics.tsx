import type { Task, TaskStageUsage, TaskUsage } from "../../lib/protocol";
import { AGENT_META } from "../common/AgentIcon";
import { laneTitle } from "../../lib/tasks";

function cost(usage?: TaskUsage): string {
  if (usage?.cost_usd === null || usage?.cost_usd === undefined) return "Custo não informado";
  const partial = usage.cost_reports < usage.reports || usage.unreported_threads > 0;
  return `US$ ${usage.cost_usd.toFixed(4).replace(".", ",")}${partial ? " · parcial" : ""}`;
}

export function TaskCost({ usage }: { usage?: TaskUsage }) {
  return <span className="task-cost muted small">{cost(usage)}</span>;
}

export function TaskConsumption({ task, stages }: { task: Task; stages?: TaskStageUsage[] }) {
  const usage = task.usage;
  return <section className="task-section task-consumption">
    <h4 className="task-section-title">Consumo da task</h4>
    <TaskCost usage={usage} />
    {usage?.reports ? <p className="muted small">Entrada: {usage.input_tokens.toLocaleString("pt-BR")} tokens · Saída: {usage.output_tokens.toLocaleString("pt-BR")} tokens</p> : <p className="muted small">Tokens não informados.</p>}
    {!!usage?.unreported_threads && <p className="muted small">Consumo não informado em {usage.unreported_threads} execução(ões).</p>}
    {!!stages?.length && <ul className="task-usage-stages">{stages.map((s, i) => <li key={i}>
      <span>{s.stage ? laneTitle(s.stage) : "Execução"} · {AGENT_META[s.agent].name}</span>
      <TaskCost usage={s.usage} /><span className="muted small">{s.usage.input_tokens + s.usage.output_tokens} tokens</span>
    </li>)}</ul>}
  </section>;
}

export function TaskPrBadge({ task }: { task: Task }) {
  if (task.pr_number === null) return null;
  const summary = task.pr_summary;
  let label = task.pr_state === "MERGED" ? "Mesclado" : task.pr_state === "CLOSED" ? "Fechado" : "Aberto";
  if (task.pr_state === "OPEN") {
    if (summary?.mergeable === "CONFLICTING") label = "Conflitos";
    else if (summary?.review_decision === "CHANGES_REQUESTED") label = "Alterações solicitadas";
    else if (summary?.checks.some((c) => ["FAILURE", "FAILED", "ERROR", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE"].includes(c.conclusion.toUpperCase()))) label = "Checks falharam";
    else if (summary?.checks.some((c) => !c.conclusion || ["PENDING", "IN_PROGRESS", "QUEUED"].includes(c.status.toUpperCase()))) label = "Checks em andamento";
    else if (summary?.review_decision === "APPROVED") label = "Aprovado";
    else if (summary?.checks.length && summary.checks.every((c) => ["SUCCESS", "NEUTRAL", "SKIPPED"].includes(c.conclusion.toUpperCase()))) label = "Checks passaram";
  }
  return <span className="task-pr-badge" title={summary ? `Consultado em ${new Date(summary.checked_at).toLocaleString("pt-BR")}` : "Estado do PR"}>PR #{task.pr_number} · {label}</span>;
}
