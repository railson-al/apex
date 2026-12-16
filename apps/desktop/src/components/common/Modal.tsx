import { useEffect, useRef, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { tabEdge, tabbables } from "../../lib/focus";

/**
 * Diálogo modal: recebe o foco ao abrir, prende o Tab dentro dele, fecha com
 * Esc ou clique no fundo e devolve o foco a quem o abriu. `bare` deixa o
 * cabeçalho por conta do conteúdo (o título continua no nome acessível).
 */
export function Modal({ title, onClose, children, wide, className, bare }: {
  title: string; onClose: () => void; children: ReactNode; wide?: boolean; className?: string; bare?: boolean;
}) {
  const ref = useRef<HTMLDivElement>(null);
  // onClose costuma ser uma arrow nova a cada render: guardada em ref para o
  // efeito rodar só na montagem (senão roubaria o foco do campo a cada render)
  const close = useRef(onClose);
  close.current = onClose;
  // só fecha se o clique começou E terminou no fundo (arrastar seleção para fora não fecha)
  const downOnBackdrop = useRef(false);

  useEffect(() => {
    const opener = document.activeElement as HTMLElement | null;
    ref.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      // Esc já tratado por algo dentro (ex.: um menu aberto) não fecha o diálogo
      if (e.key !== "Escape" || e.defaultPrevented) return;
      // com diálogos empilhados (ex.: confirmação sobre as configurações), só o de cima
      const open = document.querySelectorAll(".modal-backdrop");
      if (open[open.length - 1]?.contains(ref.current)) close.current();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      if (opener?.isConnected) opener.focus();
    };
  }, []);

  function onKeyDown(e: React.KeyboardEvent) {
    if (e.defaultPrevented) return; // já tratado (ex.: Tab dentro de um menu)
    const edge = tabEdge(e, ref.current);
    if (!edge) return;
    const els = tabbables(ref.current);
    e.preventDefault();
    (edge === "last" ? els[0] : els[els.length - 1])?.focus();
  }

  // portal no <body>: fora do contexto de empilhamento da sidebar/painéis,
  // senão o centro e o painel direito (que vêm depois no DOM) pintam por cima
  return createPortal(
    <div
      className="modal-backdrop"
      onMouseDown={(e) => { downOnBackdrop.current = e.target === e.currentTarget; }}
      onClick={(e) => { if (downOnBackdrop.current && e.target === e.currentTarget) close.current(); downOnBackdrop.current = false; }}
    >
      <div
        className={`modal ${wide ? "wide" : ""} ${className ?? ""}`} role="dialog" aria-modal="true" aria-label={title} tabIndex={-1} ref={ref}
        onKeyDown={onKeyDown}
      >
        {!bare && <h3>{title}</h3>}
        {children}
      </div>
    </div>,
    document.body,
  );
}
