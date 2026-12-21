import type { Thread } from "./types";

/** An agent is working on the thread or it waits for a slot: what it shows now may still change. */
export const isWorking = (t: Pick<Thread, "status">): boolean => t.status === "running" || t.status === "queued";

const RESUMABLE_NOTES: readonly string[] = ["interrupted", "stopped_by_user", "too_many_rounds", "not_ready"];

/**
 * The thread stopped without finishing what it was doing (a failure, the app closing, the user's Stop,
 * too many review rounds, a repository that is not ready) and Resume carries on. One rule for the board panel and the thread screen.
 */
export const canResume = (t: Pick<Thread, "status" | "note">): boolean => t.status === "failed" || RESUMABLE_NOTES.includes(t.note.type);
