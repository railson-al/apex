import { useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { useApi } from "../../lib/api";
import { getPrefs, usePrefs } from "../../lib/prefs";
import { M } from "../../lib/protocol";
import { useTheme } from "../../lib/theme";
import { Icon } from "../common/Icon";
import { PaneHeader } from "./PaneHeader";

/** O xterm desenha em canvas e não lê variáveis CSS: mesmas cores de `styles.css`, por tema. */
const THEMES = {
  dark: {
    background: "#202020", foreground: "#e6e5e3", cursor: "#e6e5e3", cursorAccent: "#202020", selectionBackground: "#2783de66",
    black: "#383836", red: "#e97366", green: "#72bc8f", yellow: "#e2b044", blue: "#5e9fe8", magenta: "#bf8eda", cyan: "#4fb9c9", white: "#d7d6d4",
    brightBlack: "#8e8b86", brightRed: "#e0aea6", brightGreen: "#a6c7b4", brightYellow: "#fbcd68", brightBlue: "#9dc0ea", brightMagenta: "#c7b3d5", brightCyan: "#99c8d3", brightWhite: "#ffffff",
  },
  light: {
    background: "#f9f8f7", foreground: "#2c2c2b", cursor: "#2c2c2b", cursorAccent: "#f9f8f7", selectionBackground: "#2783de40",
    black: "#2c2c2b", red: "#b5301f", green: "#37674c", yellow: "#836426", blue: "#355f8b", magenta: "#674d7b", cyan: "#226471", white: "#73706b",
    brightBlack: "#5f5e59", brightRed: "#924943", brightGreen: "#14702a", brightYellow: "#88522f", brightBlue: "#0069c8", brightMagenta: "#9a6bb4", brightCyan: "#226471", brightWhite: "#2c2c2b",
  },
};

/** Shell real (PTY no daemon) aberto na worktree selecionada. */
export function TerminalPane({ root, active }: { root: string; active: boolean }) {
  const api = useApi();
  const host = useRef<HTMLDivElement>(null);
  const termRef = useRef<{ term: Terminal; fit: FitAddon } | null>(null);
  const [session, setSession] = useState(0);
  const [state, setState] = useState<"starting" | "running" | "exited" | "error">("starting");
  const [err, setErr] = useState<string | null>(null);
  const theme = useTheme();

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const { termFontSize, termCursorBlink, termScrollback } = getPrefs();
    const term = new Terminal({
      fontFamily: getComputedStyle(el).getPropertyValue("--font-mono") || "monospace", fontSize: termFontSize, lineHeight: 1.25,
      cursorBlink: termCursorBlink, theme: THEMES[theme], scrollback: termScrollback, allowTransparency: true,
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
    // o tema só entra na criação; a troca é aplicada abaixo, sem reiniciar o shell
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [api, root, session]);

  // A fonte muda o tamanho da célula: o ResizeObserver reajusta as colunas na próxima mudança de tamanho.
  const { termFontSize, termCursorBlink, termScrollback } = usePrefs();
  useEffect(() => {
    if (termRef.current) Object.assign(termRef.current.term.options, { fontSize: termFontSize, cursorBlink: termCursorBlink, scrollback: termScrollback });
  }, [termFontSize, termCursorBlink, termScrollback]);
  useEffect(() => { if (termRef.current) termRef.current.term.options.theme = THEMES[theme]; }, [theme]);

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
