import { useState } from "react";
import { createPortal } from "react-dom";

/**
 * Tooltips à direita para elementos com `data-side-tip` dentro de um
 * contêiner. Ficam num portal com `position: fixed`, então não são cortados
 * por listas com rolagem (o `::before` do `[data-tip]` seria).
 */
export function useSideTips() {
  const [tip, setTip] = useState<{ text: string; x: number; y: number } | null>(null);
  const show = (e: React.SyntheticEvent<HTMLElement>) => {
    const el = (e.target as Element).closest?.<HTMLElement>("[data-side-tip]");
    const text = el?.dataset.sideTip;
    if (!el || !text || !e.currentTarget.contains(el)) return setTip(null);
    const r = el.getBoundingClientRect();
    setTip({ text, x: r.right + 8, y: r.top + r.height / 2 });
  };
  const hide = () => setTip(null);
  return {
    handlers: { onMouseOver: show, onFocus: show, onMouseLeave: hide, onBlur: hide, onMouseDown: hide, onScrollCapture: hide },
    tip: tip && createPortal(
      <div className="side-tip" role="tooltip" style={{ left: tip.x, top: tip.y }}>{tip.text}</div>,
      document.body,
    ),
  };
}
