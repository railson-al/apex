import { useRef, useState, type ReactNode } from "react";
import { useOpenFile } from "../../lib/openFile";
import { Editor } from "./Editor";

const KEY = "asaf.editorSplit";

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
      last = Math.min(0.8, Math.max(0.25, (ev.clientX - rect.left) / rect.width));
      setRatio(last);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.classList.remove("resizing");
      try { localStorage.setItem(KEY, String(last)); } catch { /* */ }
    };
    document.body.classList.add("resizing");
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  }

  return (
    <div className={`split ${shown ? "on" : ""}`} ref={box} style={shown ? { gridTemplateColumns: `${ratio}fr 6px ${1 - ratio}fr` } : undefined}>
      <div className="split-main">{children}</div>
      {shown && (
        <>
          <div className="split-handle" role="separator" aria-orientation="vertical" aria-label="Redimensionar" onPointerDown={drag} />
          <div className="split-side">
            <Editor key={`${shown.root}:${shown.path}`} root={shown.root} path={shown.path} onClose={close} />
          </div>
        </>
      )}
    </div>
  );
}
