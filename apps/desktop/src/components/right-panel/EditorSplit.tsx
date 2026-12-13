import { Suspense, lazy, useRef, useState, type ReactNode } from "react";
import { useOpenFile } from "../../lib/openFile";

// CodeMirror só é baixado quando um arquivo é aberto
const Editor = lazy(() => import("./Editor").then((m) => ({ default: m.Editor })));

const KEY = "asaf.editorSplit";
const MIN = 0.25, MAX = 0.8;
const clamp = (r: number) => Math.min(MAX, Math.max(MIN, r));
function save(r: number) {
  try { localStorage.setItem(KEY, String(r)); } catch { /* sem storage: só nesta sessão */ }
}

/** Chat à esquerda e, se houver arquivo aberto, o editor à direita com divisória arrastável. */
export function EditorSplit({ root, children }: { root: string | null; children: ReactNode }) {
  const { file, close } = useOpenFile();
  const box = useRef<HTMLDivElement>(null);
  const [ratio, setRatio] = useState(() => Number(localStorage.getItem(KEY)) || 0.5);
  const shown = file && file.root === root ? file : null;

  function drag(e: React.PointerEvent) {
    const el = box.current;
    if (!el) return;
    e.preventDefault();
    const rect = el.getBoundingClientRect();
    let last = ratio;
    const move = (ev: PointerEvent) => {
      last = clamp((ev.clientX - rect.left) / rect.width);
      setRatio(last);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
      document.body.classList.remove("resizing");
      save(last);
    };
    document.body.classList.add("resizing");
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
  }

  function onKey(e: React.KeyboardEvent) {
    const to = { ArrowLeft: ratio - 0.05, ArrowRight: ratio + 0.05, Home: MIN, End: MAX }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    setRatio(clamp(to));
    save(clamp(to));
  }

  return (
    <div className={`split ${shown ? "on" : ""}`} ref={box} style={shown ? { gridTemplateColumns: `minmax(280px, ${ratio}fr) 6px minmax(280px, ${1 - ratio}fr)` } : undefined}>
      <div className="split-main">{children}</div>
      {shown && (
        <>
          <div
            className="split-handle" role="separator" aria-orientation="vertical" aria-label="Largura do chat" tabIndex={0}
            aria-valuemin={MIN * 100} aria-valuemax={MAX * 100} aria-valuenow={Math.round(ratio * 100)}
            onPointerDown={drag} onKeyDown={onKey}
          />
          <div className="split-side">
            <Suspense fallback={<p className="pane-empty">Carregando…</p>}>
              <Editor key={`${shown.root}:${shown.path}`} root={shown.root} path={shown.path} onClose={close} />
            </Suspense>
          </div>
        </>
      )}
    </div>
  );
}
