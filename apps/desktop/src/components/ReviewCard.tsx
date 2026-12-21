import { useState } from "react";
import { api } from "../api";
import { useT } from "../i18n";
import type { ReviewReport, Thread } from "../types";
import { Button } from "./Button";
import { Dialog } from "./Dialog";

/** What the review could not check from its sandbox and only the user can: the credentials, the real services, a full environment. */
export function ManualChecks({ checks }: { checks: readonly string[] }) {
  const t = useT();
  if (checks.length === 0) return null;
  return (
    <section className="rv-sec" aria-label={t("board.review.manual")}>
      <h3 className="h-sec">{t("board.review.manual")}</h3>
      <p className="sub">{t("board.review.manualHint")}</p>
      <ul className="rv-list">{checks.map((c) => <li key={c}>{c}</li>)}</ul>
    </section>
  );
}

/** What is still wrong with the change, as the last review put it. */
export function ReviewProblems({ problems }: { problems: readonly string[] }) {
  const t = useT();
  if (problems.length === 0) return null;
  return (
    <section className="rv-sec" aria-label={t("board.review.problems")}>
      <h3 className="h-sec">{t("board.review.problems")}</h3>
      <ul className="rv-list">{problems.map((p) => <li key={p}>{p}</li>)}</ul>
    </section>
  );
}

/** The last review of a task that Review stopped: its verdict, what is wrong, what is left for the user. */
export function ReviewSummary({ review }: { review: ReviewReport }) {
  return (
    <div className="rv-body">
      {review.summary && <p className="rv-summary">{review.summary}</p>}
      <ReviewProblems problems={review.problems} />
      <ManualChecks checks={review.manualChecks} />
    </div>
  );
}

/** The question before a task is taken on although Review did not approve it. Say what the PR will carry, then ask. */
export function ApproveAnywayDialog({ thread, onClose, onDone }: { thread: Thread; onClose: () => void; onDone: () => void }) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const rounds = thread.note.type === "too_many_rounds" ? thread.note.rounds : thread.reviewRounds;
  const confirm = () => {
    setBusy(true);
    setError(null);
    api.approveReview(thread.id).then(onDone, (e: unknown) => {
      setBusy(false);
      setError(e instanceof Error ? e.message : String(e));
    });
  };
  return (
    <Dialog onClose={onClose} labelledBy="rv-confirm" wide>
      <h2 id="rv-confirm" className="h-dlg">{t("board.review.confirmTitle")}</h2>
      <p style={{ margin: 0 }}>{t("board.review.confirmText", { count: rounds })}</p>
      {thread.review && thread.review.problems.length > 0 && (
        <div className="rv-scroll rol">
          <ReviewProblems problems={thread.review.problems} />
        </div>
      )}
      {thread.review && thread.review.problems.length === 0 && <p className="sub" style={{ margin: 0 }}>{t("board.review.noProblems")}</p>}
      {thread.review && thread.review.manualChecks.length > 0 && <p className="sub" style={{ margin: 0 }}>{t("board.review.confirmManual", { count: thread.review.manualChecks.length })}</p>}
      {error && <p role="alert" className="bd-err" style={{ margin: 0 }}>{error}</p>}
      <div className="dlg-actions">
        <Button disabled={busy} onClick={onClose}>{t("common.cancel")}</Button>
        <Button variant="solid" disabled={busy} onClick={confirm}>{t("board.review.confirm")}</Button>
      </div>
    </Dialog>
  );
}

/** In the conversation of a task that Review stopped: what it said, and the way to take the task on. */
export function ReviewStoppedCard({ thread }: { thread: Thread }) {
  const t = useT();
  const [asking, setAsking] = useState(false);
  return (
    <>
      <section className="card-box cv" aria-label={t("board.review.title")}>
        <h2>{t("board.review.title")}</h2>
        {thread.review ? <ReviewSummary review={thread.review} /> : null}
        <div className="card-actions">
          <Button variant="solid" onClick={() => setAsking(true)}>{t("board.review.approveAnyway")}</Button>
        </div>
      </section>
      {asking && <ApproveAnywayDialog thread={thread} onClose={() => setAsking(false)} onDone={() => setAsking(false)} />}
    </>
  );
}
