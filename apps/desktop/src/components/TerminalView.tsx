import { FitAddon } from "@xterm/addon-fit";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import { useT } from "../i18n";
import { getStore } from "../store";
import { reportError } from "../toast";
import type { ThreadId } from "../types";
import { Button } from "./Button";

/** Colors and font come from the design tokens of the element, so a theme or font change can be applied again. */
function look(el: HTMLElement) {
  const css = getComputedStyle(el);
  const v = (name: string) => css.getPropertyValue(name).trim();
  return { fontFamily: v("--mono"), theme: { background: v("--side"), foreground: v("--ink"), cursor: v("--acc"), selectionBackground: v("--sel") } };
}

/** xterm.js bound to a terminal of the engine. Loaded lazily (see LazyTerminal): xterm is not in the main chunk. */
export default function TerminalView({ threadId }: { threadId: ThreadId }) {
  const t = useT();
  const host = useRef<HTMLDivElement>(null);
  // The shell can exit (the user typed `exit`): the box stays, with a line and a way to start another.
  const [ended, setEnded] = useState(false);
  const [round, setRound] = useState(0);

  // `round` only exists to run the effect again for a new shell.
  // biome-ignore lint/correctness/useExhaustiveDependencies: see above
  useEffect(() => {
    const el = host.current;
    if (!el) return;
    setEnded(false);
    const term = new Terminal({ ...look(el), fontSize: 12.5, lineHeight: 1.3, cursorBlink: false });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    fit.fit();

    // Paste and copy go through the browser: xterm would otherwise also send Ctrl+V to the shell.
    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown" || !(e.ctrlKey || e.metaKey)) return true;
      const key = e.key.toLowerCase();
      if (key === "v") return false;
      if (key === "c" && (e.shiftKey || term.hasSelection())) {
        void navigator.clipboard.writeText(term.getSelection()).catch(reportError);
        return false;
      }
      return true;
    });

    let id: string | null = null;
    let closed = false;
    // Output can arrive before terminalOpen resolves: keep it until the id is known, then write what is ours.
    let early: { id: string; data: string }[] | null = [];
    const closedEarly = new Set<string>();
    const unsubscribe = getStore().backend.subscribe((e) => {
      if (e.type === "terminal_closed") {
        if (early) closedEarly.add(e.terminal_id);
        else if (e.terminal_id === id) {
          id = null;
          setEnded(true);
        }
        return;
      }
      if (e.type !== "terminal_output") return;
      if (early) early.push({ id: e.terminal_id, data: e.data });
      else if (e.terminal_id === id) term.write(e.data);
    });
    // What the shell was last told, so a drag of the column sends only the grids that differ.
    const size = () => `${term.cols}x${term.rows}`;
    let sent = size();
    void api.terminalOpen(threadId, term.cols, term.rows).then((opened) => {
      if (closed) {
        void api.terminalClose(opened).catch(reportError);
        return;
      }
      id = opened;
      if (size() !== sent) {
        sent = size();
        void api.terminalResize(opened, term.cols, term.rows).catch(reportError); // resized while it was opening
      }
      for (const chunk of early ?? []) if (chunk.id === opened) term.write(chunk.data);
      early = null;
      if (closedEarly.has(opened)) {
        id = null;
        setEnded(true);
      }
    }, reportError);
    const typed = term.onData((data) => id && void api.terminalWrite(id, data).catch(reportError));

    const resize = new ResizeObserver(() => {
      if (el.clientWidth === 0 || el.clientHeight === 0) return; // hidden behind another tab or a collapsed column
      fit.fit();
      if (id && size() !== sent) {
        sent = size();
        void api.terminalResize(id, term.cols, term.rows).catch(reportError);
      }
    });
    resize.observe(el);
    // The theme is a class on the app root: follow it.
    const root = el.closest(".fx");
    const theme = new MutationObserver(() => {
      const next = look(el);
      term.options.theme = next.theme;
      term.options.fontFamily = next.fontFamily;
    });
    if (root) theme.observe(root, { attributes: true, attributeFilter: ["class"] });

    return () => {
      closed = true;
      theme.disconnect();
      resize.disconnect();
      typed.dispose();
      unsubscribe();
      if (id) void api.terminalClose(id).catch(reportError);
      term.dispose();
    };
  }, [threadId, round]);

  return (
    <>
      <div ref={host} className="term-box" />
      {ended && (
        <div className="term-ended" role="status">
          <span className="sub">{t("threads.terminal.ended")}</span>
          <Button compact onClick={() => setRound((n) => n + 1)}>{t("threads.terminal.reopen")}</Button>
        </div>
      )}
    </>
  );
}
