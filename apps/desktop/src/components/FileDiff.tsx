import { useEffect, useState } from "react";
import { api } from "../api";
import { useT } from "../i18n";
import { reportError } from "../toast";
import type { FileDiff as Diff, ThreadId } from "../types";
import { DiffView } from "./DiffView";

type Props = {
  threadId: ThreadId;
  path: string;
  /** Changes when the file did: the diff is read again, and the old one stays on screen until the new one arrives. */
  refreshKey?: string | number;
};

/** The diff of one file of the thread's working folder, loaded here. Long ones stay virtualised in DiffView. */
export function FileDiff({ threadId, path, refreshKey = "" }: Props) {
  const t = useT();
  const [got, setGot] = useState<{ threadId: ThreadId; path: string; diff: Diff } | null>(null);

  // biome-ignore lint/correctness/useExhaustiveDependencies: refreshKey only says "read it again"
  useEffect(() => {
    let stale = false;
    api.fileDiff(threadId, path).then((diff) => { if (!stale) setGot({ threadId, path, diff }); }, reportError);
    return () => { stale = true; };
  }, [threadId, path, refreshKey]);

  const diff = got?.threadId === threadId && got.path === path ? got.diff : null;
  if (!diff) return null;
  if (diff.binary) return <p className="diff-note">{t("diff.binary")}</p>;
  if (diff.lines.length === 0) return <p className="diff-note">{t("diff.empty")}</p>;
  return <DiffView lines={diff.lines} truncated={diff.truncated} />;
}
