import { useLayoutEffect, useMemo, useRef } from "react";
import { Icon } from "../../components/Icon";
import { useLocale, useT } from "../../i18n";
import { activityText, noteText } from "../../i18n/describe";
import { getStore, useAccounts, useItem, useThreadItems } from "../../store";
import type { ItemId, Thread, ToolCall } from "../../types";
import { StatusIcon } from "../../components/StatusIcon";
import { ReviewStoppedCard } from "../../components/ReviewCard";
import { reviewStopped } from "../../threadState";
import { ItemView, type ThreadContext, ThreadCtx } from "./Items";

const NEAR_BOTTOM = 48;
const NEAR_TOP = 80;

/** The line under the chat: what the agent is doing now, taken from the call still running, else from the note. */
function LiveLine({ thread, lastId }: { thread: Thread; lastId: ItemId | null }) {
  const t = useT();
  const locale = useLocale();
  const accounts = useAccounts();
  const last = useItem(lastId ?? "");
  const running = last?.body.type === "tools" ? last.body.calls.findLast((c: ToolCall) => c.status === "running") : undefined;
  const failedWithoutError = thread.status === "failed" && last?.body.type !== "error";
  const show = thread.status === "running" || thread.status === "queued" || failedWithoutError;
  const text = !show ? "" : running ? activityText(t, running.activity) : noteText(t, locale, thread.note, thread, accounts);
  return (
    <div className="live" aria-live="polite" style={{ color: thread.status === "failed" ? "var(--red)" : "var(--mute)" }}>
      {text && (
        <>
          <StatusIcon status={thread.status} />
          <span>{text}</span>
        </>
      )}
    </div>
  );
}

type Props = { thread: Thread; onChangePlan: () => void; empty: React.ReactNode };

export function Conversation({ thread, onChangePlan, empty }: Props) {
  const t = useT();
  const { ids, hasMore, loading } = useThreadItems(thread.id);
  const scroller = useRef<HTMLDivElement>(null);
  const inner = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const pending = useRef<{ height: number; top: number } | null>(null);
  const first = ids[0];

  // A different thread starts at the bottom.
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs when the thread changes
  useLayoutEffect(() => {
    stick.current = true;
    if (scroller.current) scroller.current.scrollTop = scroller.current.scrollHeight;
  }, [thread.id]);

  // Content grows (new item, streaming text): follow it only when the reader is at the bottom.
  useLayoutEffect(() => {
    const el = inner.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(() => {
      const box = scroller.current;
      if (box && stick.current) box.scrollTop = box.scrollHeight;
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Older items were put above: keep what the reader was looking at where it was.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the first id changing is the signal
  useLayoutEffect(() => {
    const box = scroller.current;
    if (!box || !pending.current || loading) return;
    box.scrollTop = pending.current.top + (box.scrollHeight - pending.current.height);
    pending.current = null;
  }, [first, loading]);

  const older = () => {
    const box = scroller.current;
    if (!box || !hasMore || loading) return;
    pending.current = { height: box.scrollHeight, top: box.scrollTop };
    void getStore().loadOlder(thread.id);
  };

  const planItemId = useMemo(() => ids.findLast((id) => getStore().item(id)?.body.type === "plan") ?? null, [ids]);
  const ctx = useMemo<ThreadContext>(() => ({ thread, planItemId, onChangePlan }), [thread, planItemId, onChangePlan]);

  return (
    <div
      ref={scroller}
      className="rol conv-scroll"
      onScroll={(e) => {
        const el = e.currentTarget;
        stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < NEAR_BOTTOM;
        if (el.scrollTop < NEAR_TOP) older();
      }}
    >
      <div ref={inner} className="conv">
        {hasMore && (
          <button type="button" className="ghost btn btn-compact more" disabled={loading} onClick={older}>
            <Icon name="chevronDown" size={16} style={{ transform: "rotate(180deg)" }} />
            {t("threads.older")}
          </button>
        )}
        {ids.length === 0 && !loading && empty}
        <ThreadCtx.Provider value={ctx}>
          {ids.map((id) => <ItemView key={id} id={id} />)}
        </ThreadCtx.Provider>
        {reviewStopped(thread) && <ReviewStoppedCard thread={thread} />}
        <LiveLine thread={thread} lastId={ids.at(-1) ?? null} />
      </div>
    </div>
  );
}
