import { useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { useApi } from "../../lib/api";
import { getPrefs, usePrefs } from "../../lib/prefs";
import { M } from "../../lib/protocol";
import { Icon } from "../common/Icon";
import { PaneHeader } from "./PaneHeader";

const THEME = {
  background: "#111118", foreground: "#d9d9e3", cursor: "#9cb4e8", cursorAccent: "#111118",
  selectionBackground: "#5266eb66",
  black: "#1c1c28", red: "#ef8a95", green: "#7fd1a8", yellow: "#e8c27c", blue: "#7f93f5", magenta: "#a78bfa", cyan: "#5ec8c8", white: "#d9d9e3",
  brightBlack: "#5f5f78", brightRed: "#f5a3ac", brightGreen: "#9be0bd", brightYellow: "#f0d49c", brightBlue: "#9cb4e8", brightMagenta: "#c0aafc", brightCyan: "#86dada", brightWhite: "#ededf3",
};

/** Shell real (PTY no daemon) aberto na worktree selecionada. */
export function TerminalPane({ root, active }: { root: string; active: boolean }) {
  const api = useApi();
  const host = useRef<HTMLDivElement>(null);
  const termRef = useRef<{ term: Terminal; fit: FitAddon } | null>(null);
  const [session, setSession] = useState(0);
  const [state, setState] = useState<"starting" | "running" | "exited" | "error">("starting");
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const { termFontSize, termCursorBlink, termScrollback } = getPrefs();
    const term = new Terminal({
      fontFamily: '"JetBrains Mono", "IBM Plex Mono", ui-monospace, monospace', fontSize: termFontSize, lineHeight: 1.25,
      cursorBlink: termCursorBlink, theme: THEME, scrollback: termScrollback, allowTransparency: true,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(el);
    termRef.current = { term, fit };
    try { fit.fit(); } catch { /* ainda invisível */ }

    let id: string | null = null;
    let disposed = false;
    // saída que chega antes de conhecermos o id do terminal
    const early = new Map<string, string[]>();
    setState("starting");
    setErr(null);

    const unsub = api.onNotification((n) => {
      const nid = (n.params as { id?: string }).id;
      if (!nid) return;
      if (n.method === M.EV_TERM_OUTPUT) {
        const data = (n.params as { data: string }).data;
        if (nid === id) term.write(data);
        else if (id === null) early.set(nid, [...(early.get(nid) ?? []), data]);
      } else if (n.method === M.EV_TERM_EXIT && nid === id) {
        term.write("\r\n\x1b[2m[processo encerrado]\x1b[0m\r\n");
        id = null;
        setState("exited");
      }
    });

    api.call<{ id: string }>(M.TERM_OPEN, { root, cols: term.cols, rows: term.rows }).then(
      (r) => {
        if (disposed) { void api.call(M.TERM_CLOSE, { id: r.id }); return; }
        id = r.id;
        early.get(r.id)?.forEach((d) => term.write(d));
        early.clear();
        setState("running");
      },
      (e) => { if (!disposed) { setErr(String(e)); setState("error"); } },
    );

    const input = term.onData((data) => { if (id) void api.call(M.TERM_WRITE, { id, data }); });
    const ro = new ResizeObserver(() => {
      if (!el.offsetWidth) return;
      try { fit.fit(); } catch { return; }
      if (id) void api.call(M.TERM_RESIZE, { id, cols: term.cols, rows: term.rows }).catch(() => {});
    });
    ro.observe(el);

    return () => {
      disposed = true;
      ro.disconnect();
      input.dispose();
      unsub();
      if (id) void api.call(M.TERM_CLOSE, { id }).catch(() => {});
      term.dispose();
      termRef.current = null;
    };
  }, [api, root, session]);

  // Preferências mudam com o terminal escondido pela página de configurações;
  // o ResizeObserver reajusta as colunas quando ele volta a aparecer.
  const { termFontSize, termCursorBlink, termScrollback } = usePrefs();
  useEffect(() => {
    if (termRef.current) Object.assign(termRef.current.term.options, { fontSize: termFontSize, cursorBlink: termCursorBlink, scrollback: termScrollback });
  }, [termFontSize, termCursorBlink, termScrollback]);

  // ao voltar para a aba: reajusta e foca
  useEffect(() => {
    if (!active || !termRef.current) return;
    const { term, fit } = termRef.current;
    requestAnimationFrame(() => { try { fit.fit(); } catch { /* */ } term.focus(); });
  }, [active]);

  const name = root.split(/[\\/]/).filter(Boolean).pop();
  return (
    <div className="pane terminal-pane">
      <PaneHeader
        title="Terminal"
        subtitle={<><span className={`term-dot ${state}`} />{name}</>}
        actions={
          <button className="pane-btn" onClick={() => setSession((s) => s + 1)} aria-label="Reiniciar terminal" data-tip="Novo shell">
            <Icon name="refresh" size={15} />
          </button>
        }
      />
      {err && <div className="error" role="alert">{err}</div>}
      <div className="term-host" ref={host} onClick={() => termRef.current?.term.focus()} />
    </div>
  );
}
