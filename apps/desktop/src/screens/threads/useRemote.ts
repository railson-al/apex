import { useCallback, useEffect, useRef, useState } from "react";
import { getStore } from "../../store";
import { reportError } from "../../toast";
import type { ThreadId } from "../../types";

const COALESCE_MS = 150;

/**
 * Loads data of one thread for a panel tab. It runs when the tab mounts, so a hidden tab costs
 * nothing, and again on the engine's FilesChanged event (bursts are merged) or when the window
 * gains focus. A slow answer that arrives after a newer request is dropped.
 */
export function useRemote<T>(threadId: ThreadId, load: (id: ThreadId) => Promise<T>, when: { files?: boolean; focus?: boolean }) {
  const [data, setData] = useState<T | undefined>(undefined);
  const loadRef = useRef(load);
  loadRef.current = load;
  const latest = useRef(0);
  const reload = useCallback(() => {
    const mine = ++latest.current;
    loadRef.current(threadId).then((v) => { if (mine === latest.current) setData(v); }, reportError);
  }, [threadId]);
  const { files, focus } = when;

  useEffect(() => {
    reload();
    return () => { latest.current++; };
  }, [reload]);
  useEffect(() => {
    if (!files) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const off = getStore().backend.subscribe((e) => {
      if (e.type !== "files_changed" || e.thread_id !== threadId) return;
      clearTimeout(timer);
      timer = setTimeout(reload, COALESCE_MS);
    });
    return () => { off(); clearTimeout(timer); };
  }, [files, threadId, reload]);
  useEffect(() => {
    if (!focus) return;
    window.addEventListener("focus", reload);
    return () => window.removeEventListener("focus", reload);
  }, [focus, reload]);
  return [data, reload] as const;
}
