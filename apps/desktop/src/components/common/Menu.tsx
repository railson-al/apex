import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { tabEdge } from "../../lib/focus";

export interface MenuOption { value: string; label: string; hint?: string; icon?: ReactNode; tone?: string }

/**
 * Dropdown no estilo popover: abre acima do gatilho, arredondado, com marcação
 * do item escolhido. Fecha com Esc, clique fora ou ao escolher.
 */
export function Menu({ label, title, value, options, onChange, trigger, disabled, className, align = "start", side = "up", hideTitle, action }: {
  label: string; title?: string; value: string | undefined; options: MenuOption[];
  onChange: (v: string) => void; trigger: ReactNode; disabled?: boolean; className?: string;
  /** Escolher executa algo em vez de guardar um valor: sem item marcado e sem seta no gatilho. */
  action?: boolean;
  align?: "start" | "end";
  /** Abre acima (padrão, para o composer) ou abaixo do gatilho. */
  side?: "up" | "down";
  hideTitle?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  /** Fecha pelo teclado ou por escolha: o foco volta ao gatilho. */
  const closeToTrigger = () => { setOpen(false); triggerRef.current?.focus(); };
  const list = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => { if (!root.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener("mousedown", onDown);
    // foca o item marcado
    (list.current?.querySelector<HTMLElement>('.menu-item[aria-checked="true"]')
      ?? list.current?.querySelector<HTMLElement>('.menu-item'))?.focus();
    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  // gatilho perto da borda direita: empurra o menu para dentro da janela
  useLayoutEffect(() => {
    const el = open && list.current;
    if (!el) return;
    const over = el.getBoundingClientRect().right - (window.innerWidth - 8);
    if (over > 0) el.style.marginLeft = `${-over}px`;
  }, [open]);

  function onKey(e: React.KeyboardEvent) {
    if (!open) return;
    if (e.key === "Escape") { e.preventDefault(); closeToTrigger(); return; }
    // Tab circula dentro do menu; sair pelas bordas fecha e volta ao gatilho
    if (tabEdge(e, list.current)) { e.preventDefault(); closeToTrigger(); return; }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
    const items = Array.from(list.current?.querySelectorAll<HTMLElement>('.menu-item') ?? []);
    if (!items.length) return;
    e.preventDefault();
    const i = items.indexOf(document.activeElement as HTMLElement); // -1: no gatilho
    if (e.key === "Home") return items[0].focus();
    if (e.key === "End") return items[items.length - 1].focus();
    if (e.key === "ArrowDown") return items[(i + 1) % items.length].focus();
    items[i <= 0 ? items.length - 1 : i - 1].focus();
  }

  return (
    <div className={`menu ${side} ${className ?? ""}`} ref={root} onKeyDown={onKey}>
      <button
        ref={triggerRef} type="button" className="menu-trigger" aria-label={label} title={title} aria-haspopup="menu"
        aria-expanded={open} data-value={value ?? ""} disabled={disabled} onClick={() => setOpen((o) => !o)}
      >
        {trigger}
        {!action && <svg className="menu-caret" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2.4} strokeLinecap="round" aria-hidden><path d="M6 15l6-6 6 6" /></svg>}
      </button>
      {open && (
        <div className={`menu-pop ${align} ${side}`} role="menu" aria-label={label} ref={list}>
          {!hideTitle && <div className="menu-title">{label}</div>}
          <div className="menu-list">
          {options.map((o, idx) => (
            <button
              key={o.value} type="button" role={action ? "menuitem" : "menuitemradio"} data-v={o.value} aria-checked={action ? undefined : o.value === value} aria-label={o.label}
              // roving tabindex: só um item na ordem do Tab (o marcado, ou o 1º); o resto pelas setas
              tabIndex={(options.some((x) => x.value === value) ? o.value === value : idx === 0) ? 0 : -1}
              className={`menu-item ${o.tone ?? ""}`} onClick={() => { onChange(o.value); closeToTrigger(); }}
            >
              {o.icon && <span className="menu-item-icon">{o.icon}</span>}
              <span className="menu-item-text">
                <span className="menu-item-label">{o.label}</span>
                {o.hint && <span className="menu-item-hint">{o.hint}</span>}
              </span>
              {!action && <svg className="menu-check" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2.2} strokeLinecap="round" strokeLinejoin="round" aria-hidden><path d="M5 12.5l4.5 4.5L19 7.5" /></svg>}
            </button>
          ))}
          </div>
        </div>
      )}
    </div>
  );
}
