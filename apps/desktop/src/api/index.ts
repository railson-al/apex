import { isTauri } from "@tauri-apps/api/core";
import { BACKEND_METHODS, type Backend } from "./backend";
import { createTauriBackend } from "./tauri";

export type { Backend } from "./backend";

let current: Backend | null = null;

function active(): Backend {
  if (!current) throw new Error("backend not loaded: call loadBackend() before rendering");
  return current;
}

/**
 * The backend every component talks to. Methods forward to whichever backend `loadBackend`
 * picked, so importing `api` never pulls the demo data into the Tauri bundle.
 */
export const api: Backend = Object.fromEntries(
  BACKEND_METHODS.map((name) => [name, (...args: unknown[]) => Reflect.apply(Reflect.get(active(), name), active(), args)]),
) as unknown as Backend;

/** Tauri when running inside the app; otherwise the in-memory demo, loaded by dynamic import. */
export async function loadBackend(): Promise<Backend> {
  if (isTauri()) {
    current = createTauriBackend();
  } else if (import.meta.env.DEV) {
    // Only the dev server runs outside Tauri, so the release bundle does not carry the demo data.
    const { createDemoBackend } = await import("./demo");
    current = createDemoBackend();
  } else {
    throw new Error("Apex needs its engine: run it with `pnpm tauri dev` or the packaged app");
  }
  return current;
}

export function setBackend(backend: Backend): void {
  current = backend;
}

export const runningInTauri = (): boolean => isTauri();
