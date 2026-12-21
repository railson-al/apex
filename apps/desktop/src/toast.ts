import { useSyncExternalStore } from "react";

const SHOW_MS = 3200;
let message = "";
let timer: ReturnType<typeof setTimeout> | undefined;
const listeners = new Set<() => void>();

/** Shows a message at the bottom of the window for a few seconds, replacing any current one. */
export function showToast(text: string): void {
  clearTimeout(timer);
  message = text;
  for (const l of listeners) l();
  timer = setTimeout(() => {
    message = "";
    for (const l of listeners) l();
  }, SHOW_MS);
}

/** For `.catch(reportError)`: shows an engine error as a toast. */
export function reportError(error: unknown): void {
  showToast(error instanceof Error ? error.message : String(error));
}

export function useToast(): string {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => message,
  );
}
