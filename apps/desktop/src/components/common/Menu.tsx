import { useEffect, useRef, useState, type ReactNode } from "react";
import { tabEdge } from "../../lib/focus";

export interface MenuOption { value: string; label: string; hint?: string; icon?: ReactNode; tone?: string }

/**
 * Dropdown no estilo popover: abre acima do gatilho, arredondado, com marcação
 * do item escolhido. Fecha com Esc, clique fora ou ao escolher.
 */
export function Menu({ label, title, value, options, onChange, trigger, disabled, className, footer, align = "start", side = "up", search, hideTitle, tabs, action }: {
  label: string; title?: string; value: string | undefined; options: MenuOption[];
  onChange: (v: string) => void; trigger: ReactNode; disabled?: boolean; className?: string;
  /** Conteúdo extra no fim do popover (ex.: campo de modelo livre). Recebe `close`. */
  footer?: (close: () => void) => ReactNode;
  /** Escolher executa algo em vez de guardar um valor: sem item marcado e sem seta no gatilho. */
  action?: boolean;
  align?: "start" | "end";
  /** Abre acima (padrão, para o composer) ou abaixo do gatilho. */
  side?: "up" | "down";
  /** Campo de busca no topo; `onSubmit` recebe o texto quando Enter não casa nenhuma opção. */
  hideTitle?: boolean;
  search?: { placeholder: string; onSubmit?: (text: string) => void };
  /** Abas acima da busca (ex.: assinaturas). Trocar de aba só navega; quem escolhe é `onChange`. */
  tabs?: { items: { value: string; label: string; icon?: ReactNode }[]; value: string; onChange: (v: string) => void };
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  /** Fecha pelo teclado ou por escolha: o foco volta ao gatilho. */
  const closeToTrigger = () => { setOpen(false); triggerRef.current?.focus(); };
  const list = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => { if (!root.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener("mousedown", onDown);
    setQuery("");
    // foca a busca, ou o item marcado
    (list.current?.querySelector<HTMLElement>(".menu-search input")
      ?? list.current?.querySelector<HTMLElement>('.menu-item[aria-checked="true"]')
      ?? list.current?.querySelector<HTMLElement>('.menu-item'))?.focus();
    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  const q = query.trim().toLowerCase();
  const shown = q ? options.filter((o) => [o.label, o.hint, o.value].some((t) => t?.toLowerCase().includes(q))) : options;

  function onKey(e: React.KeyboardEvent) {
    if (!open) return;
    if (e.key === "Escape") { e.preventDefault(); closeToTrigger(); return; }
    // Tab circula dentro do menu; sair pelas bordas fecha e volta ao gatilho
    if (tabEdge(e, list.current)) { e.preventDefault(); closeToTrigger(); return; }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
    const items = Array.from(list.current?.querySelectorAll<HTMLElement>('.menu-item') ?? []);
    if (!items.length) return;
    // setas no campo livre do rodapé ou nos segmentos ficam com eles
    const active = document.activeElement as HTMLElement;
    const input = list.current?.querySelector<HTMLElement>(".menu-search input");
    if (!items.includes(active) && active !== input && active !== triggerRef.current) return;
    e.preventDefault();
    const i = items.indexOf(active); // -1: na busca (ou no gatilho)
    if (e.key === "Home") return items[0].focus();
    if (e.key === "End") return items[items.length - 1].focus();
    if (e.key === "ArrowDown") return items[(i + 1) % items.length].focus();
    // ArrowUp: da busca vai ao último; do primeiro volta à busca (se houver)
    if (i === -1) return items[items.length - 1].focus();
    if (i === 0 && input) return input.focus();
    items[(i - 1 + items.length) % items.length].focus();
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
          {tabs && (
            <div className="menu-tabs" role="tablist" aria-label="Assinaturas">
              {tabs.items.map((t) => (
                <button key={t.value} type="button" role="tab" aria-selected={t.value === tabs.value} className="menu-tab"
                  onClick={() => tabs.onChange(t.value)}>
                  {t.icon}<span>{t.label}</span>
                </button>
              ))}
            </div>
          )}
          {search ? (
            <form
              className="menu-search"
              onSubmit={(e) => {
                e.preventDefault();
                const q = query.trim();
                if (!q) return;
                const hit = shown.find((o) => o.value === q || o.label.toLowerCase() === q.toLowerCase()) ?? (search.onSubmit ? undefined : shown[0]);
                if (hit) onChange(hit.value);
                else search.onSubmit?.(q);
                closeToTrigger();
              }}
            >
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" aria-hidden><circle cx="11" cy="11" r="6.5" /><path d="M20 20l-4.2-4.2" /></svg>
              <input aria-label={search.placeholder} placeholder={search.placeholder} value={query} onChange={(e) => setQuery(e.target.value)} />
            </form>
          ) : !hideTitle && <div className="menu-title">{label}</div>}
          <div className="menu-list">
          {shown.length === 0 && <div className="menu-empty">{search?.onSubmit ? "Enter para usar este nome de modelo" : "Nada encontrado"}</div>}
          {shown.map((o, idx) => (
            <button
              key={o.value} type="button" role={action ? "menuitem" : "menuitemradio"} data-v={o.value} aria-checked={action ? undefined : o.value === value} aria-label={o.label}
              // roving tabindex: só um item na ordem do Tab (o marcado, ou o 1º); o resto pelas setas
              tabIndex={(shown.some((x) => x.value === value) ? o.value === value : idx === 0) ? 0 : -1}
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
          {footer?.(closeToTrigger)}
        </div>
      )}
    </div>
  );
}
