import { createContext, memo, useContext, useMemo, useState } from "react";
import { api } from "../../api";
import { Button } from "../../components/Button";
import { Icon, type IconName } from "../../components/Icon";
import { selectionSummary } from "../../components/ModelPicker";
import { type Key, useT } from "../../i18n";
import { activityText } from "../../i18n/describe";
import { useAccounts, useItem } from "../../store";
import { reportError } from "../../toast";
import type { ActivityKind, AgentStage, ItemId, PermissionDecision, PermissionRequest, Plan, Thread, ToolCall } from "../../types";
import { Markdown, parseMarkdown } from "./markdown";
import { summarizeTools } from "./toolSummary";

/** What the plan and permission cards need to know about the thread; the other items never read it. */
export type ThreadContext = { thread: Thread; planItemId: ItemId | null; onChangePlan: () => void };
export const ThreadCtx = createContext<ThreadContext | null>(null);
function useThreadCtx(): ThreadContext {
  const ctx = useContext(ThreadCtx);
  if (!ctx) throw new Error("conversation item outside a thread");
  return ctx;
}

/** One conversation item. It reads its own content, so a text delta re-renders only the message it belongs to. */
export const ItemView = memo(function ItemView({ id }: { id: ItemId }) {
  const t = useT();
  const item = useItem(id);
  if (!item) return null;
  const body = item.body;
  switch (body.type) {
    case "user":
      return <p className="msg-user cv">{body.text}</p>;
    case "agent":
      return <AgentText text={body.text} />;
    case "tools":
      return <ToolsCard calls={body.calls} />;
    case "plan":
      return <PlanCard id={id} plan={body.plan} />;
    case "permission":
      return <PermissionCard request={body.request} />;
    case "stage_start":
      return <StageStart stage={body.stage} selection={body.selection} />;
    case "approved_anyway":
      return <p className="perm-done cv"><span style={{ display: "inline-flex", color: "var(--mute)" }}><Icon name="check" size={16} /></span><span>{t("threads.review.approvedAnyway")}</span></p>;
    case "error":
      return <p className="msg-error cv"><Icon name="failed" size={16} />{body.message}</p>;
  }
});

function AgentText({ text }: { text: string }) {
  // Parsing depends on this message only, and only this component re-renders while it streams.
  const blocks = useMemo(() => parseMarkdown(text), [text]);
  return <div className="md cv"><Markdown blocks={blocks} /></div>;
}

const TOOL_KEY: Record<ActivityKind, Key> = {
  read: "threads.tools.read", search: "threads.tools.search", edit: "threads.tools.edit", command: "threads.tools.command",
  web: "threads.tools.web", think: "threads.tools.think", other: "threads.tools.other",
};
const CALL_ICON = { running: "running", done: "check", failed: "failed" } as const satisfies Record<ToolCall["status"], IconName>;

function ToolsCard({ calls }: { calls: readonly ToolCall[] }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const rows = summarizeTools(calls);
  if (rows.length === 0) return null;
  return (
    <div className="toolcard cv">
      <button type="button" className="tools-head" aria-expanded={open} title={t(open ? "threads.tools.hide" : "threads.tools.show")} onClick={() => setOpen(!open)}>
        {rows.map((r) => (
          <span key={r.kind} className="tool-row">
            <span className="tool-ico" style={r.failed > 0 ? { color: "var(--red)" } : undefined}><Icon name={r.failed > 0 ? "failed" : "check"} size={16} /></span>
            <span className="grow">{t(TOOL_KEY[r.kind], { count: r.count })}</span>
            {r.failed > 0 && <span className="tool-bad">{t("threads.tools.failed", { count: r.failed })}</span>}
            <span className="tool-detail ell">
              {r.added > 0 || r.removed > 0 ? `+${r.added} \u2212${r.removed}` : r.detail}
            </span>
          </span>
        ))}
      </button>
      {open && (
        <ul className="tool-calls" aria-label={t("threads.tools.calls")}>
          {calls.map((c) => (
            <li key={c.id} className={c.status === "failed" ? "bad" : undefined}>
              <span className={c.status === "running" ? "spin tool-ico" : "tool-ico"}><Icon name={CALL_ICON[c.status]} size={14} /></span>
              <span className="grow ell">{activityText(t, c.activity)}</span>
              {c.status === "failed" && <span className="tool-bad">{t("threads.tools.failed", { count: 1 })}</span>}
              {(c.added || c.removed) ? <span className="tool-detail num">{`+${c.added ?? 0} \u2212${c.removed ?? 0}`}</span> : null}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function PlanCard({ id, plan }: { id: ItemId; plan: Plan }) {
  const t = useT();
  const { thread, planItemId, onChangePlan } = useThreadCtx();
  const waiting = planItemId === id && thread.status === "needs_you" && thread.note.type === "plan_ready";
  return (
    <section className="card-box cv" aria-label={t("threads.plan.title")}>
      <h2>{t("threads.plan.title")}</h2>
      <ol className="plan-steps">{plan.steps.map((s) => <li key={s}>{s}</li>)}</ol>
      <div className="card-actions">
        <Button variant="solid" disabled={!waiting} onClick={() => void api.approvePlan(thread.id).catch(reportError)}>{t("threads.plan.approve")}</Button>
        <Button disabled={!waiting} onClick={onChangePlan}>{t("threads.plan.change")}</Button>
      </div>
    </section>
  );
}

const DECISION_KEY = { allow: "threads.permission.allowed", allow_for_session: "threads.permission.allowedSession", deny: "threads.permission.denied" } as const satisfies Record<PermissionDecision, Key>;

function PermissionCard({ request }: { request: PermissionRequest }) {
  const t = useT();
  const { thread } = useThreadCtx();
  const [busy, setBusy] = useState(false);
  const answer = (decision: PermissionDecision) => {
    setBusy(true);
    api.answerPermission(thread.id, request.id, decision).catch((e: unknown) => {
      setBusy(false);
      reportError(e);
    });
  };
  // The engine answers what waits (but not a push), so the card settles by itself.
  const goAutomatic = () => {
    setBusy(true);
    // A push stays waiting, so the buttons must not stay locked.
    api.setThreadPermission(thread.id, "full").catch(reportError).finally(() => setBusy(false));
  };
  const what = activityText(t, request.activity);
  if (request.decision !== null) {
    const denied = request.decision === "deny";
    return (
      <p className="perm-done cv">
        <span style={{ color: denied ? "var(--red)" : "var(--mute)", display: "inline-flex" }}><Icon name={denied ? "failed" : "check"} size={16} /></span>
        <span>{t(DECISION_KEY[request.decision])}: {what}</span>
      </p>
    );
  }
  return (
    <section className="card-box cv" aria-label={t("threads.permission.title")}>
      <h2>{t("threads.permission.title")}</h2>
      <p className="perm-what">{what}</p>
      <pre className="md-code perm-detail">{request.detail}</pre>
      <div className="card-actions">
        <Button variant="solid" disabled={busy} onClick={() => answer("allow")}>{t("threads.permission.allow")}</Button>
        <Button disabled={busy} onClick={() => answer("allow_for_session")}>{t("threads.permission.allowSession")}</Button>
        <Button variant="danger" disabled={busy} onClick={() => answer("deny")}>{t("threads.permission.deny")}</Button>
        <Button disabled={busy} title={t("threads.permission.autoHint")} onClick={goAutomatic}>{t("threads.permission.auto")}</Button>
      </div>
    </section>
  );
}

function StageStart({ stage, selection }: { stage: AgentStage; selection: Thread["selection"] }) {
  const t = useT();
  const accounts = useAccounts();
  return (
    <div className="stage-start cv">
      <span>{t("threads.stageStart", { stage: t(`stage.${stage}`), model: selectionSummary(t, accounts, selection) })}</span>
    </div>
  );
}
