import { useState } from "react";
import { createPortal } from "react-dom";

/**
 * Tooltips para elementos com `data-side-tip` dentro de um contêiner: abaixo do
 * elemento, ou acima quando ele está na metade de baixo da janela. Ficam num
 * portal com `position: fixed`, então não são cortados por listas com rolagem
 * (o `::before` do `[data-tip]` seria).
 */
export function useSideTips() {
  const [tip, setTip] = useState<{ text: string; x: number; y: number; above: boolean } | null>(null);
  const show = (e: React.SyntheticEvent<HTMLElement>) => {
    const el = (e.target as Element).closest?.<HTMLElement>("[data-side-tip]");
    const text = el?.dataset.sideTip;
    if (!el || !text || !e.currentTarget.contains(el)) return setTip(null);
    const r = el.getBoundingClientRect();
    const above = r.top > window.innerHeight / 2;
    setTip({ text, x: r.left, y: above ? r.top - 6 : r.bottom + 6, above });
  };
  const hide = () => setTip(null);
  return {
    handlers: { onMouseOver: show, onFocus: show, onMouseLeave: hide, onBlur: hide, onMouseDown: hide, onScrollCapture: hide },
    tip: tip && createPortal(
      <div className={`side-tip ${tip.above ? "above" : ""}`} role="tooltip" style={{ left: tip.x, top: tip.y }}>{tip.text}</div>,
      document.body,
    ),
  };
}
