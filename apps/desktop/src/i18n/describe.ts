import type { Account, Activity, Missing, Note, Provider, Stage, Thread } from "../types";
import type { Key, Locale, T } from ".";
import { en } from "./en";
import { formatTime } from "./format";

export const providerName = (t: T, provider: Provider): string => t(`provider.${provider}`);

const PLANS: Readonly<Record<string, string>> = {
  free: "Free", go: "Go", plus: "Plus", pro: "Pro", max: "Max", team: "Team", business: "Business", enterprise: "Enterprise", edu: "Edu",
};

/** A plan word as the provider says it ("pro"), proper-cased when the app knows it and as received otherwise. */
export const planName = (plan: string): string => PLANS[plan.trim().toLowerCase()] ?? plan;

/**
 * The nickname of an account. When another account of the same provider has the same nickname, the
 * e-mail goes with it ("Pessoal, ana@example.com"), so the two can be told apart wherever they are named.
 */
export function accountName(accounts: readonly Account[], account: Account): string {
  const twin = accounts.some((a) => a.id !== account.id && a.provider === account.provider && a.name === account.name);
  return twin && account.email ? `${account.name}, ${account.email}` : account.name;
}

/** "Claude, Pessoal": provider and nickname in one line of text. */
export const accountLabel = (t: T, accounts: readonly Account[], account: Account): string =>
  `${providerName(t, account.provider)}, ${accountName(accounts, account)}`;

export const activityText = (t: T, a: Activity): string => t(`activity.${a.kind}`, { target: a.target });

const START: Partial<Record<Stage, Key>> = {
  searching: "note.startingSearching",
  planning: "note.startingPlanning",
  implementation: "note.startingImplementation",
  review: "note.startingReview",
};
const WORK: Partial<Record<Stage, Key>> = {
  searching: "note.workingSearching",
  planning: "note.workingPlanning",
  implementation: "note.workingImplementation",
  review: "note.workingReview",
};

const NOT_READY: Record<Missing, Key> = {
  commit: "note.notReadyCommit",
  remote: "note.notReadyRemote",
  gh: "note.notReadyGh",
};

type NoteContext = Pick<Thread, "stage" | "reviewRounds">;

/**
 * The short line under a thread title. The engine sends a structured Note; "Starting" and
 * "Working" without an activity are worded after the stage the task is in.
 */
export function noteText(
  t: T,
  locale: Locale,
  note: Note,
  ctx: NoteContext,
  accounts: readonly Account[],
): string {
  switch (note.type) {
    case "none":
      return "";
    case "write_first_message":
      return t("note.writeFirstMessage");
    case "starting":
      return t((ctx.stage && START[ctx.stage]) || "note.starting");
    case "working":
      if (note.activity) return activityText(t, note.activity);
      if (ctx.stage === "review" && ctx.reviewRounds > 0) return t("note.workingReviewRound", { round: ctx.reviewRounds + 1 });
      return t((ctx.stage && WORK[ctx.stage]) || "note.working");
    case "waiting_permission":
      return t("note.waitingPermission");
    case "plan_ready":
      return t("note.planReady");
    case "answered":
      return t("note.answered");
    case "stopped_by_user":
      return t("note.stoppedByUser");
    case "interrupted":
      return t("note.interrupted");
    case "in_queue":
      return note.position === 1
        ? t("note.inQueue1")
        : note.position === 2
          ? t("note.inQueue2")
          : t("note.inQueueN", { position: note.position });
    case "not_ready":
      return t(NOT_READY[note.missing]);
    case "waiting_account": {
      const found = accounts.find((a) => a.id === note.account_id);
      const account = found ? `${providerName(t, found.provider)} (${accountName(accounts, found)})` : "";
      return note.resets_at === null
        ? t("note.waitingAccount", { account })
        : t("note.waitingAccountUntil", { account, time: formatTime(locale, note.resets_at) });
    }
    case "too_many_rounds":
      return t("note.tooManyRounds", { count: note.rounds });
    case "returned_by_review":
      return t("note.returnedByReview");
    case "pr_open":
      return t("note.prOpen", { number: note.number });
    case "pr_merged":
      return t("note.prMerged", { number: note.number });
    case "worktree_kept":
      return t("note.worktreeKept");
    case "failed":
      return t("note.failed", { message: note.message });
  }
}

/** Display name of a reasoning level. Levels the app does not know are shown as the provider spelled them. */
export function levelName(t: T, effort: string): string {
  const key = `level.${effort}`;
  return isKey(key) ? t(key) : effort;
}

/** The sentence under the level pills, or "" for a level the app has no copy for. */
export function levelHint(t: T, effort: string): string {
  const key = `level.${effort}.hint`;
  return isKey(key) ? t(key) : "";
}

function isKey(key: string): key is Key {
  return key in en;
}
