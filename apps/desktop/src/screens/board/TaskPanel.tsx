import { useEffect, useState } from "react";
import { api } from "../../api";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { DiffView } from "../../components/DiffView";
import { ApproveAnywayDialog, ManualChecks, ReviewSummary } from "../../components/ReviewCard";
import { Icon, type IconName } from "../../components/Icon";
import { Select } from "../../components/Select";
import { StatusIcon } from "../../components/StatusIcon";
import { AccountTag } from "../../components/AccountMark";
import { useLocale, useT } from "../../i18n";
import { useFormat } from "../../i18n/format";
import { noteText } from "../../i18n/describe";
import { nav } from "../../nav";
import { canResume, isWorking, reviewStopped } from "../../threadState";
import { useAccounts, useBoard, useProjectBoards, useProjects } from "../../store";
import { showToast } from "../../toast";
import type { Account, CheckState, ChangedFile, FileDiff, Permission, PullRequest, Selection, Stage, Thread } from "../../types";
import { PERMISSIONS } from "../threads/Composer";
import { STAGES, folderKept } from "./boardLogic";

const modelName = (accounts: readonly Account[], sel: Selection | null | undefined): string =>
  (sel && accounts.find((a) => a.id === sel.accountId)?.models.find((m) => m.id === sel.model)?.name) || sel?.model || "";

const CHECK_ICON: Record<CheckState, IconName> = { passed: "check", pending: "queued", failed: "failed", skipped: "minus" };
const CHECK_COLOR: Record<CheckState, string> = { passed: "var(--acc)", pending: "var(--mute)", failed: "var(--red)", skipped: "var(--mute)" };
const MOVABLE = STAGES.filter((s) => s !== "done");

type Props = { thread: Thread; onClose: () => void; onMove: (target: Stage) => void };

export function TaskPanel({ thread, onClose, onMove }: Props) {
  const t = useT();
  const locale = useLocale();
  const accounts = useAccounts();
  const projects = useProjects();
  const board = useBoard();
  const projectBoards = useProjectBoards();
  const [text, setText] = useState("");
  const [returning, setReturning] = useState(false);
  const [approving, setApproving] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [fresh, setFresh] = useState<PullRequest | null>(null);

  const stage = thread.stage;
  const planVariant = stage === "planning" && thread.plan !== null && thread.note.type === "plan_ready";
  const needsResume = canResume(thread);
  const stopped = reviewStopped(thread);
  // A returned task keeps its old PR, which lacks the new commits, until the new version is published: while it works (or waits for a slot), or when its publish failed or was stopped, merging would be wrong, so the status line wins.
  const prVariant = stage === "done" && thread.pr !== null && thread.pr.state !== "merged" && !needsResume && !isWorking(thread);
  const pr = fresh ?? thread.pr;
  const cfg = projectBoards[thread.projectId] ?? board;
  const project = projects.find((p) => p.id === thread.projectId)?.name ?? "";
  const line = noteText(t, locale, thread.note, thread, accounts);
  const keptPath = thread.note.type === "worktree_kept" ? thread.note.path : null;

  // The engine only learns about a merge done on GitHub by asking: on open and when the window gains focus.
  const id = thread.id;
  useEffect(() => {
    if (!prVariant) return;
    let alive = true;
    // A failed refresh keeps the last known PR on screen: a toast on every focus would only nag.
    const run = () => void api.prRefresh(id).then((p) => alive && p && setFresh(p)).catch(() => undefined);
    run();
    window.addEventListener("focus", run);
    return () => {
      alive = false;
      window.removeEventListener("focus", run);
    };
  }, [id, prVariant]);

  /** Runs a command and closes the panel on success; an error stays in the panel. */
  const act = (fn: () => Promise<void>, done?: () => void) => {
    setBusy(true);
    setError(null);
    fn().then(() => { done?.(); onClose(); }, (e: unknown) => setError(e instanceof Error ? e.message : String(e))).finally(() => setBusy(false));
  };

  /** The toast also says when the folder was kept: the task stays on the board for it. */
  const merge = async (number: number) => {
    await api.mergePr(id);
    const merged = (await api.snapshot()).threads.find((x) => x.id === id);
    const kept = merged?.note.type === "worktree_kept" ? merged.note.path : null;
    showToast(kept === null ? t("board.pr.merged", { number }) : t("board.pr.mergedKept", { number, path: kept }));
  };
  /** The panel stays open: the task shows what became of it. */
  const stop = () => {
    setError(null);
    api.stopThread(id).catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)));
  };
  const openThread = () => nav.openThread(thread.id);
  /** What the agent may do without asking; it also answers a request that waits. */
  const setPermission = (p: Permission) => {
    setError(null);
    api.setThreadPermission(id, p).catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)));
  };
  const planModel = modelName(accounts, thread.stageModels.planning ?? thread.selection);
  const reviewModel = modelName(accounts, thread.stageModels.review ?? cfg?.stages.review?.selection);

  return (
    <>
    <Dialog variant="side" onClose={onClose} labelledBy="bd-task">
      <header className="sheet-head">
        <div className="col" style={{ flex: 1, minWidth: 0, gap: 4 }}>
          <h2 id="bd-task" className="h-dlg balance">{thread.title}</h2>
          <p className="mute" style={{ margin: 0 }}>{t("board.panel.stage", { project, stage: stage ? t(`stage.${stage}`) : "" })}<AccountTag account={accounts.find((a) => a.id === thread.selection.accountId)} /></p>
        </div>
        <button type="button" className="wc" aria-label={t("board.panel.close")} onClick={onClose}><Icon name="close" size={16} /></button>
      </header>
      <div className="bd-panel-body rol">
        <p>{thread.description}</p>

        {planVariant && thread.plan && (
          <>
            <section className="bd-sec">
              <h3>{t("board.plan.title", { model: planModel })}</h3>
              <ol>{thread.plan.steps.map((s) => <li key={s}>{s}</li>)}</ol>
            </section>
            <section className="bd-sec" style={{ gap: 8 }}>
              <h3>{t("board.plan.files")}</h3>
              <div className="bd-files">{thread.plan.files.map((f) => <div key={f}>{f}</div>)}</div>
            </section>
            {thread.plan.tests.length > 0 && (
              <section className="bd-sec" style={{ gap: 8 }}>
                <h3>{t("board.plan.tests")}</h3>
                <ul style={{ margin: 0, paddingLeft: 20, display: "flex", flexDirection: "column", gap: 6 }}>{thread.plan.tests.map((x) => <li key={x}>{x}</li>)}</ul>
              </section>
            )}
            {thread.research && (
              <section className="bd-sec" style={{ gap: 8 }}>
                <h3>{t("board.plan.research")}</h3>
                <p>{thread.research}</p>
              </section>
            )}
            <label className="bd-field">
              <span>{t("board.plan.change")}</span>
              <textarea className="input" rows={3} value={text} onChange={(e) => setText(e.target.value)} placeholder={t("board.plan.placeholder")} />
            </label>
          </>
        )}

        {prVariant && pr && <PrBody thread={thread} pr={pr} reviewModel={reviewModel} returning={returning} text={text} setText={setText} />}

        {!planVariant && !prVariant && (
          <>
            {line && (
              <div className="bd-statline" style={{ color: thread.status === "needs_you" ? "var(--warn)" : thread.status === "failed" ? "var(--red)" : undefined }}>
                <StatusIcon status={thread.status} />
                <span>{line}</span>
              </div>
            )}
            {thread.note.type === "waiting_permission" && (
              <div className="bd-field">
                <p role="status" style={{ margin: 0 }}>{t("board.panel.permission")}</p>
                <Button style={{ alignSelf: "flex-start" }} title={t("threads.permission.autoHint")} disabled={thread.permission === "full"} onClick={() => setPermission("full")}>{t("threads.permission.auto")}</Button>
              </div>
            )}
            {keptPath !== null && <p>{t("board.panel.kept", { path: keptPath })}</p>}
            {stopped && thread.review && (
              <section className="rv-sec" aria-label={t("board.review.title")}>
                <h3 className="h-sec">{t("board.review.title")}</h3>
                <ReviewSummary review={thread.review} />
              </section>
            )}
            {!folderKept(thread) && (
              <div className="bd-field">
                <span>{t("board.panel.stageLabel")}</span>
                <Select aria-label={t("board.panel.stageLabel")} value={stage ?? "backlog"} options={(stage === "done" ? STAGES : MOVABLE).map((s) => ({ value: s, label: t(`stage.${s}`) }))} onChange={onMove} />
              </div>
            )}
            <div className="bd-field">
              <span>{t("board.panel.access")}</span>
              <Select aria-label={t("board.panel.access")} value={thread.permission} options={PERMISSIONS.map((p) => ({ value: p, label: t(`permission.${p}`) }))} onChange={setPermission} />
            </div>
          </>
        )}
        {error && <p role="alert" className="bd-err">{error}</p>}
      </div>
      <footer className="sheet-foot">
        <Button style={{ marginRight: "auto" }} variant={folderKept(thread) ? "solid" : undefined} onClick={openThread}>{t("board.panel.openThread")}</Button>
        {isWorking(thread) && (
          <Button disabled={busy} onClick={() => stop()}>{t("board.panel.stop")}</Button>
        )}
        {!planVariant && !prVariant && needsResume && (
          <Button variant={stopped ? undefined : "solid"} disabled={busy} onClick={() => act(() => api.resumeThread(id))}>{t("board.panel.resume")}</Button>
        )}
        {stopped && (
          <Button variant="solid" disabled={busy} onClick={() => setApproving(true)}>{t("board.review.approveAnyway")}</Button>
        )}
        {planVariant && (
          <>
            <Button disabled={busy || !text.trim()} onClick={() => act(() => api.requestPlanChange(id, text.trim()))}>{t("board.plan.requestChange")}</Button>
            <Button variant="solid" disabled={busy} onClick={() => act(() => api.approvePlan(id))}>{t("board.plan.approve")}</Button>
          </>
        )}
        {prVariant && pr && (returning ? (
          <>
            <Button disabled={busy} onClick={() => { setReturning(false); setText(""); }}>{t("common.cancel")}</Button>
            <Button variant="solid" disabled={busy} onClick={() => act(() => api.returnTask(id, text.trim() || undefined))}>{t("board.pr.return")}</Button>
          </>
        ) : (
          <>
            <Button disabled={busy} onClick={() => setReturning(true)}>{t("board.pr.return")}</Button>
            <Button variant="solid" disabled={busy} onClick={() => act(() => merge(pr.number))}>{t("board.pr.merge", { base: pr.base })}</Button>
          </>
        ))}
      </footer>
    </Dialog>
    {approving && <ApproveAnywayDialog thread={thread} onClose={() => setApproving(false)} onDone={onClose} />}
    </>
  );
}

function PrBody({ thread, pr, reviewModel, returning, text, setText }: { thread: Thread; pr: PullRequest; reviewModel: string; returning: boolean; text: string; setText: (s: string) => void }) {
  const t = useT();
  const f = useFormat();
  const added = pr.files.reduce((n, x) => n + x.added, 0);
  const removed = pr.files.reduce((n, x) => n + x.removed, 0);
  const summaryLine = pr.reviewSummary?.split(/(?<=\.)\s/)[0] ?? "";
  return (
    <>
      <section>
        <h3 className="h-sec" style={{ marginBottom: 4 }}>{t("board.pr.title", { number: pr.number, base: pr.base })}</h3>
        {pr.checks.map((c) => (
          <div key={c.name} className="bd-check">
            <span className="ico" style={{ color: CHECK_COLOR[c.state] }}><Icon name={CHECK_ICON[c.state]} size={16} /></span>
            <span className="grow">{c.name}</span>
            <span className="sub">{c.seconds === null ? "" : f.seconds(c.seconds)}</span>
          </div>
        ))}
        {pr.reviewedBy && (
          <div className="bd-check" title={pr.reviewSummary ?? undefined}>
            <span className="ico"><Icon name="check" size={16} /></span>
            <span className="grow">{reviewModel ? t("board.pr.review", { model: reviewModel }) : t("board.pr.reviewBy", { provider: t(`provider.${pr.reviewedBy}`) })}</span>
            <span className="sub">{summaryLine}</span>
          </div>
        )}
      </section>
      {thread.review?.verdict === "approved_anyway" && <p className="rv-summary">{t("board.pr.approvedAnyway")}</p>}
      {thread.review && <ManualChecks checks={thread.review.manualChecks} />}
      <section className="bd-sec">
        <div className="bd-total">
          <h3 className="h-sec">{t("board.pr.files", { count: pr.files.length })}</h3>
          <span><span className="a">+{added}</span> <span className="r">−{removed}</span></span>
        </div>
        {pr.files.map((file, i) => <PrFile key={file.path} id={thread.id} file={file} first={i === 0} />)}
      </section>
      {returning && (
        <label className="bd-field">
          <span>{t("board.pr.returnLabel")}</span>
          <textarea className="input" rows={3} value={text} onChange={(e) => setText(e.target.value)} placeholder={t("board.pr.returnPlaceholder")} />
        </label>
      )}
    </>
  );
}

/** The first file opens as in the prototype; the others are rows that load their diff when expanded. */
function PrFile({ id, file, first }: { id: string; file: ChangedFile; first: boolean }) {
  const t = useT();
  const [open, setOpen] = useState(first);
  const [diff, setDiff] = useState<FileDiff | "error" | null>(null);
  useEffect(() => {
    if (!open || diff) return;
    let alive = true;
    api.prFileDiff(id, file.path).then((d) => alive && setDiff(d), () => alive && setDiff("error"));
    return () => { alive = false; };
  }, [open, diff, id, file.path]);
  if (!open) {
    return (
      <button type="button" className="bd-frow ghost" aria-expanded="false" onClick={() => setOpen(true)}>
        <span>{file.path}</span><span className="cnt">+{file.added} −{file.removed}</span>
      </button>
    );
  }
  return (
    <div className="bd-box">
      <button type="button" aria-expanded="true" onClick={() => setOpen(false)}>{file.path}</button>
      {diff === "error" ? <p role="alert" className="bd-err" style={{ margin: 12 }}>{t("board.pr.diffError")}</p>
        : diff ? <DiffView lines={diff.lines} truncated={diff.truncated} density="roomy" />
        : <p className="sub" style={{ margin: 12 }}>{t("common.loading")}</p>}
    </div>
  );
}
