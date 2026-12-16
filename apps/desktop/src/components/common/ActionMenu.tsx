import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Icon, type IconName } from "./Icon";

export interface Action { label: string; icon?: IconName; onSelect: () => void; disabled?: boolean; danger?: boolean }

/**
 * Menu de ações (cada item executa algo; para escolher um valor, use `Menu`).
 * Fica num portal com posição fixa para não ser cortado por painéis com rolagem.
 */
export function ActionMenu({ label, className, disabled, actions, children }: {
  label: string; className?: string; disabled?: boolean; children: ReactNode;
  /** Grupos, separados por uma linha. */
  actions: Action[][];
}) {
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const pop = useRef<HTMLDivElement>(null);
  const close = (refocus: boolean) => { setOpen(false); if (refocus) trigger.current?.focus(); };

  useLayoutEffect(() => {
    if (!open) { setPos(null); return; }
    const t = trigger.current?.getBoundingClientRect();
    const { offsetHeight: h, offsetWidth: w } = pop.current ?? { offsetHeight: 0, offsetWidth: 0 };
    if (!t) return;
    const below = t.bottom + 4;
    setPos({
      top: below + h > window.innerHeight - 8 ? Math.max(8, t.top - h - 4) : below, 
      // alinhado à direita do gatilho; sem espaço (ex.: na sidebar), à esquerda
      left: t.right - w < 8 ? t.left : t.right - w,
    });
  }, [open]);
  useEffect(() => { if (pos) items()[0]?.focus(); }, [pos]);
  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node;
      if (!pop.current?.contains(t) && !trigger.current?.contains(t)) setOpen(false);
    };
    const onResize = () => setOpen(false);
    document.addEventListener("mousedown", onDown);
    window.addEventListener("resize", onResize);
    return () => { document.removeEventListener("mousedown", onDown); window.removeEventListener("resize", onResize); };
  }, [open]);

  const items = () => Array.from(pop.current?.querySelectorAll<HTMLElement>('[role="menuitem"]:not(:disabled)') ?? []);

  function onKey(e: React.KeyboardEvent) {
    if (e.key === "Escape" || e.key === "Tab") { e.preventDefault(); close(true); return; }
    const all = items();
    const i = all.indexOf(document.activeElement as HTMLElement);
    const to = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: all.length - 1 }[e.key];
    if (to === undefined || !all.length) return;
    e.preventDefault();
    all[(to + all.length) % all.length].focus();
  }

  return (
    <>
      <button
        ref={trigger} type="button" className={className} aria-label={label} title={label} aria-haspopup="menu" aria-expanded={open}
        disabled={disabled} onClick={() => setOpen((o) => !o)}
      >
        {children}
      </button>
      {open && createPortal(
        <div ref={pop} className="action-menu" role="menu" aria-label={label} onKeyDown={onKey} style={pos ?? { visibility: "hidden" }}>
          {actions.map((group, g) => (
            <div key={g} role="group" className="action-group">
              {group.map((a) => (
                <button
                  key={a.label} type="button" role="menuitem" tabIndex={-1} disabled={a.disabled}
                  className={`action-item ${a.danger ? "danger" : ""}`} onClick={() => { close(true); a.onSelect(); }}
                >
                  <span className="action-icon">{a.icon && <Icon name={a.icon} size={16} />}</span>
                  {a.label}
                </button>
              ))}
            </div>
          ))}
        </div>,
        document.body,
      )}
    </>
  );
}
