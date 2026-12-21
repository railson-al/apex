import type { Thread } from "./types";

/** An agent is working on the thread or it waits for a slot: what it shows now may still change. */
export const isWorking = (t: Pick<Thread, "status">): boolean => t.status === "running" || t.status === "queued";

const RESUMABLE_NOTES: readonly string[] = ["interrupted", "stopped_by_user", "too_many_rounds", "not_ready"];

/**
 * The thread stopped without finishing what it was doing (a failure, the app closing, the user's Stop,
 * too many review rounds, a repository that is not ready) and Resume carries on. One rule for the board panel and the thread screen.
 */
/** Review sent the task back as often as the rules allow and it waits for the user, who can take it on as it is. */
export const reviewStopped = (t: Pick<Thread, "stage" | "status" | "note">): boolean => t.stage === "review" && t.status === "needs_you" && t.note.type === "too_many_rounds";

export const canResume = (t: Pick<Thread, "status" | "note">): boolean => t.status === "failed" || RESUMABLE_NOTES.includes(t.note.type);
