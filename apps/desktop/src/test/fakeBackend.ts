import type { Backend } from "../api/backend";
import type { CoreEvent, Item, Snapshot } from "../types";
import { createDemoBackend } from "../api/demo";

/** A backend whose item pages and snapshot the test controls, and whose events it emits by hand. */
export function fakeBackend(over: { snapshot?: () => Promise<Snapshot>; threadItems?: Backend["threadItems"] } = {}) {
  const demo = createDemoBackend({ now: 1_700_000_000_000 });
  const listeners = new Set<(e: CoreEvent) => void>();
  const backend: Backend = {
    ...demo,
    snapshot: over.snapshot ?? demo.snapshot,
    threadItems: over.threadItems ?? demo.threadItems,
    subscribe: (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
  };
  return { backend, emit: (e: CoreEvent) => { for (const l of listeners) l(e); }, demo };
}

export const agentItem = (threadId: string, seq: number, text: string): Item => ({
  id: `${threadId}-${seq}`, threadId, seq, createdAt: seq, body: { type: "agent", text },
});
