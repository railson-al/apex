import "@fontsource-variable/geist";
import "@fontsource-variable/geist-mono";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { loadBackend } from "./api";
import { initStore } from "./store";
import "./styles.css";

/** The shell creates the window hidden; it appears once the first frame is painted. */
function showWindowAfterFirstFrame() {
  if (!isTauri()) return;
  requestAnimationFrame(() => requestAnimationFrame(() => void getCurrentWindow().show()));
}

async function boot() {
  const el = document.getElementById("root");
  if (!el) return;
  try {
    const store = initStore(await loadBackend());
    await store.start();
    createRoot(el).render(<StrictMode><App /></StrictMode>);
  } catch (e) {
    // Even a failure before React must leave something readable, and a window that can be seen.
    el.textContent = e instanceof Error ? e.message : String(e);
    el.style.cssText = "padding:24px;font:14px system-ui,sans-serif";
  }
  showWindowAfterFirstFrame();
}

void boot();
