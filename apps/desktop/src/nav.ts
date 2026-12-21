import { useSyncExternalStore } from "react";
import { demoParams } from "./demoParams";
import type { ThreadId } from "./types";

export type Screen = "threads" | "board" | "settings";
export type SettingsTab = "providers" | "stages" | "data" | "appearance" | "about";

export type NavState = {
  screen: Screen;
  /** Thread open on the threads screen. Null = the first one. */
  threadId: ThreadId | null;
  /** Task whose side panel is open on the board. */
  taskId: ThreadId | null;
  /** Board: the "new task" dialog is open. */
  newTask: boolean;
  settingsTab: SettingsTab;
};

let state: NavState = {
  screen: demoParams.screen,
  threadId: demoParams.thread,
  taskId: demoParams.open,
  newTask: demoParams.newTask,
  settingsTab: demoParams.tab,
};
const listeners = new Set<() => void>();

function set(next: Partial<NavState>) {
  state = { ...state, ...next };
  for (const l of listeners) l();
}

/** In-memory navigation. There is no URL router: the window has three screens. */
export const nav = {
  get: () => state,
  openThreads: () => set({ screen: "threads" }),
  openThread: (threadId: ThreadId) => set({ screen: "threads", threadId }),
  openBoard: (taskId: ThreadId | null = null) => set({ screen: "board", taskId, newTask: false }),
  setTask: (taskId: ThreadId | null) => set({ taskId }),
  setNewTask: (newTask: boolean) => set({ newTask }),
  openSettings: (settingsTab: SettingsTab = state.settingsTab) => set({ screen: "settings", settingsTab }),
  setSettingsTab: (settingsTab: SettingsTab) => set({ settingsTab }),
};

export function useNav(): NavState {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    () => state,
  );
}
