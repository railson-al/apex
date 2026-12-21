import { Suspense, lazy } from "react";
import type { ThreadId } from "../types";

const TerminalView = lazy(() => import("./TerminalView"));

/** The terminal panel. xterm loads the first time it is shown. */
export function LazyTerminal({ threadId }: { threadId: ThreadId }) {
  return (
    <Suspense fallback={<div className="term-box" />}>
      <TerminalView threadId={threadId} />
    </Suspense>
  );
}
