import { api } from "../../api";
import { Button } from "../../components/Button";
import { Icon, type IconName } from "../../components/Icon";
import { useLocale, useT } from "../../i18n";
import { formatAgo, formatSeconds } from "../../i18n/format";
import { providerName } from "../../i18n/describe";
import { nav } from "../../nav";
import { useThread } from "../../store";
import type { CheckState, PrState, ThreadId } from "../../types";
import { openExternal } from "./external";
import { useRemote } from "./useRemote";

const CHECK: Record<CheckState, { icon: IconName; color: string }> = {
  passed: { icon: "check", color: "var(--acc)" },
  failed: { icon: "failed", color: "var(--red)" },
  pending: { icon: "queued", color: "var(--mute)" },
  skipped: { icon: "minus", color: "var(--mute)" },
};

export function PrTab({ threadId }: { threadId: ThreadId }) {
  const t = useT();
  const locale = useLocale();
  const thread = useThread(threadId);
  const [pr] = useRemote(threadId, api.prRefresh, { focus: true });
  if (pr === undefined) return <div className="panel-body" />;
  if (pr === null) return <div className="rol panel-body pr"><p className="git-none">{t("threads.pr.none")}</p></div>;
  const ago = formatAgo(locale, pr.openedAt);
  const state: Record<PrState, string> = { merged: t("pr.merged"), open: t("pr.open", { ago }), draft: t("pr.draft", { ago }), closed: t("pr.closed") };
  const reviewable = (pr.state === "open" || pr.state === "draft") && thread?.stage !== null && thread !== undefined;
  return (
    <div className="rol panel-body pr">
      <div className="col" style={{ gap: 4 }}>
        <h2 className="pr-title">{pr.title}</h2>
        <p className="sub" style={{ margin: 0 }}>{t("pr.toBase", { number: pr.number, base: pr.base, state: state[pr.state] })}</p>
      </div>
      {pr.checks.length > 0 && (
        <div>
          <h3 className="h-sec pr-h">{t("threads.pr.checks")}</h3>
          {pr.checks.map((c) => (
            <div key={c.name} className="pr-check">
              <span style={{ display: "inline-flex", color: CHECK[c.state].color }}><Icon name={CHECK[c.state].icon} size={16} /></span>
              <span className="grow">{c.name}</span>
              <span className="sub">{c.seconds === null ? "" : formatSeconds(locale, c.seconds)}</span>
            </div>
          ))}
        </div>
      )}
      {pr.reviewSummary && (
        <div>
          <h3 className="h-sec pr-h">{pr.reviewedBy ? t("threads.pr.reviewBy", { provider: providerName(t, pr.reviewedBy) }) : t("threads.pr.review")}</h3>
          <p style={{ margin: 0 }} className="pretty">{pr.reviewSummary}</p>
        </div>
      )}
      <div className="col" style={{ gap: 8 }}>
        {reviewable && <Button variant="solid" onClick={() => nav.openBoard(threadId)}>{t("threads.pr.openReview")}</Button>}
        <Button onClick={() => openExternal(pr.url)}>{t("threads.pr.github")}</Button>
      </div>
    </div>
  );
}
