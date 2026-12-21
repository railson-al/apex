import { type ReactNode, useCallback, useEffect, useId, useRef, useState } from "react";
import { api } from "../api";
import { type Locale, useLocale, useT } from "../i18n";
import { accountName, planName, providerName } from "../i18n/describe";
import { formatTime } from "../i18n/format";
import { useAccounts } from "../store";
import type { Account, AccountId, AccountUsage, UsageWindow } from "../types";
import { AccountMark } from "./AccountMark";
import { Button } from "./Button";
import { Dialog } from "./Dialog";

/** What the dialog knows of one account. Each account has its own, so a slow or failing one holds nobody. */
type Reading = { state: "loading" } | { state: "ok"; usage: AccountUsage } | { state: "error"; message: string };

/** Share of the limit where the bar turns amber and where it turns red. The words say the same, so color is never alone. */
export const HIGH = 75;
export const CRITICAL = 90;
const DAY = 86_400_000;

export type Level = "normal" | "high" | "critical";
export const levelOf = (percent: number): Level => (percent >= CRITICAL ? "critical" : percent >= HIGH ? "high" : "normal");

/** Subscription accounts that are logged in: the only ones the program can say anything about. */
const askable = (a: Account) => a.kind === "subscription" && (a.state.type === "ready" || a.state.type === "limited");

/** "Resets at 17:40", "Resets tomorrow at 02:10", "Resets in 3 days". `now` is the clock of the caller, for tests. */
export function resetText(t: ReturnType<typeof useT>, locale: Locale, resetsAt: number | null, now: number): string {
  if (resetsAt === null) return t("usage.resets.unknown");
  const left = resetsAt - now;
  if (left <= 0) return t("usage.resets.past");
  if (left >= DAY) return t("usage.resets.days", { count: Math.round(left / DAY) });
  const time = formatTime(locale, resetsAt);
  const sameDay = new Date(resetsAt).toDateString() === new Date(now).toDateString();
  return t(sameDay ? "usage.resets.at" : "usage.resets.tomorrow", { time });
}

function Bar({ window: w, account, now }: { window: UsageWindow; account: string; now: number }) {
  const t = useT();
  const locale = useLocale();
  const percent = Math.min(100, Math.max(0, w.usedPercent));
  const level = levelOf(percent);
  const shown = new Intl.NumberFormat(locale, { style: "percent", maximumFractionDigits: 0 }).format(percent / 100);
  const label = w.kind.type === "week_of_model" ? t("usage.window.week_of_model", { model: w.kind.name }) : t(`usage.window.${w.kind.type}`);
  const reset = resetText(t, locale, w.resetsAt, now);
  return (
    <div className="usage-win">
      <div className="usage-row">
        <span>{label}</span>
        <span className="usage-pct" data-level={level}>
          {level !== "normal" && <strong>{t(`usage.level.${level}`)}</strong>}
          {t("usage.percent", { percent: shown })}
        </span>
      </div>
      <div
        className="usage-bar"
        data-level={level}
        role="progressbar"
        aria-label={t("usage.bar", { window: label, account })}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(percent)}
        aria-valuetext={`${t("usage.percent", { percent: shown })}. ${reset}`}
      >
        <span style={{ width: `${percent}%` }} />
      </div>
      <span className="sub">{reset}</span>
    </div>
  );
}

function Block({ account, accounts, reading, onRetry }: { account: Account; accounts: readonly Account[]; reading: Reading | undefined; onRetry: () => void }) {
  const t = useT();
  const locale = useLocale();
  const name = accountName(accounts, account);
  const label = t("usage.account", { provider: providerName(t, account.provider), name });
  let body: ReactNode;
  if (account.kind !== "subscription") {
    body = <p className="sub usage-note">{t("usage.apiKey")}</p>;
  } else if (!askable(account)) {
    body = <p className="sub usage-note">{t("usage.disconnected")}</p>;
  } else if (!reading || reading.state === "loading") {
    body = <p className="sub usage-note" role="status">{t("usage.loading")}</p>;
  } else if (reading.state === "error") {
    body = (
      <div className="usage-note">
        <p className="usage-err" role="alert">{t("usage.error", { message: reading.message })}</p>
        <Button compact onClick={onRetry}>{t("usage.retry")}</Button>
      </div>
    );
  } else if (reading.usage.windows.length === 0) {
    body = <p className="sub usage-note">{t("usage.none")}</p>;
  } else {
    body = (
      <>
        {reading.usage.windows.map((w) => (
          <Bar key={w.kind.type === "week_of_model" ? `m:${w.kind.name}` : w.kind.type} window={w} account={label} now={reading.usage.readAt} />
        ))}
        <span className="sub">{t("usage.readAt", { time: formatTime(locale, reading.usage.readAt) })}</span>
      </>
    );
  }
  return (
    <section className="usage-acct" aria-label={label}>
      <h3 className="usage-head">
        <AccountMark color={account.color} />
        <span className="ell">{label}</span>
        {account.plan && <span className="usage-plan">{planName(account.plan)}</span>}
      </h3>
      {body}
    </section>
  );
}

/** How much of each subscription is used. It reads when it opens and when asked; answers that arrive after it closes are dropped. */
export function UsageDialog({ onClose }: { onClose: () => void }) {
  const t = useT();
  const id = useId();
  const accounts = useAccounts();
  const [readings, setReadings] = useState<Readonly<Record<AccountId, Reading>>>({});
  const alive = useRef(true);
  // The newest request of each account: an older answer that arrives later is not shown.
  const newest = useRef(new Map<AccountId, number>());

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const read = useCallback((accountId: AccountId) => {
    const ticket = (newest.current.get(accountId) ?? 0) + 1;
    newest.current.set(accountId, ticket);
    const settle = (reading: Reading) => {
      if (alive.current && newest.current.get(accountId) === ticket) setReadings((r) => ({ ...r, [accountId]: reading }));
    };
    setReadings((r) => ({ ...r, [accountId]: { state: "loading" } }));
    api.accountUsage(accountId).then(
      (usage) => settle({ state: "ok", usage }),
      (e: unknown) => settle({ state: "error", message: e instanceof Error ? e.message : String(e) }),
    );
  }, []);

  // Opening reads every account that can say; an account that appears while it is open is read too.
  const wanted = accounts.filter(askable).map((a) => a.id);
  const key = wanted.join("\n");
  // biome-ignore lint/correctness/useExhaustiveDependencies: `key` stands for `wanted`
  useEffect(() => {
    for (const accountId of wanted) if (!newest.current.has(accountId)) read(accountId);
  }, [key, read]);

  const busy = wanted.some((a) => readings[a]?.state === "loading");
  return (
    <Dialog onClose={onClose} labelledBy={id} wide>
      <div className="dlg-head">
        <h2 id={id} className="h-dlg">{t("usage.title")}</h2>
        <Button compact disabled={busy || wanted.length === 0} onClick={() => wanted.forEach(read)}>{t("usage.refresh")}</Button>
      </div>
      <p className="sub pretty" style={{ margin: 0 }}>{t("usage.hint")}</p>
      <div className="usage-list rol">
        {accounts.length === 0 && <p className="sub">{t("usage.empty")}</p>}
        {accounts.map((a) => (
          <Block key={a.id} account={a} accounts={accounts} reading={readings[a.id]} onRetry={() => read(a.id)} />
        ))}
      </div>
      <div className="dlg-actions">
        <Button onClick={onClose}>{t("common.close")}</Button>
      </div>
    </Dialog>
  );
}
