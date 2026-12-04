import { useEffect, useRef, useState, type ReactNode } from "react";

export interface MenuOption { value: string; label: string; hint?: string; icon?: ReactNode; tone?: string }

/**
 * Dropdown no estilo popover: abre acima do gatilho, arredondado, com marcação
 * do item escolhido. Fecha com Esc, clique fora ou ao escolher.
 */
export function Menu({ label, title, value, options, onChange, trigger, disabled, className, footer, align = "start", side = "up", search, hideTitle }: {
  label: string; title?: string; value: string | undefined; options: MenuOption[];
  onChange: (v: string) => void; trigger: ReactNode; disabled?: boolean; className?: string;
  /** Conteúdo extra no fim do popover (ex.: campo de modelo livre). Recebe `close`. */
  footer?: (close: () => void) => ReactNode;
  align?: "start" | "end";
  /** Abre acima (padrão, para o composer) ou abaixo do gatilho. */
  side?: "up" | "down";
  /** Campo de busca no topo; `onSubmit` recebe o texto quando Enter não casa nenhuma opção. */
  hideTitle?: boolean;
  search?: { placeholder: string; onSubmit?: (text: string) => void };
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [query, setQuery] = useState("");

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => { if (!root.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener("mousedown", onDown);
    setQuery("");
    // foca a busca, ou o item marcado
    (list.current?.querySelector<HTMLElement>(".menu-search input")
      ?? list.current?.querySelector<HTMLElement>('[aria-checked="true"], [role="menuitemradio"]'))?.focus();
    return () => document.removeEventListener("mousedown", onDown);
  }, [open]);

  const q = query.trim().toLowerCase();
  const shown = q ? options.filter((o) => [o.label, o.hint, o.value].some((t) => t?.toLowerCase().includes(q))) : options;

  function onKey(e: React.KeyboardEvent) {
    if (e.key === "Escape") { e.preventDefault(); setOpen(false); return; }
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const items = Array.from(list.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"]') ?? []);
    if (!items.length) return;
    e.preventDefault();
    const i = items.indexOf(document.activeElement as HTMLElement); // -1 na busca → primeiro item
    const next = e.key === "ArrowDown" ? (i + 1) % items.length : (i - 1 + items.length) % items.length;
    items[next].focus();
  }

  return (
    <div className={`menu ${side} ${className ?? ""}`} ref={root} onKeyDown={onKey}>
      <button
        type="button" className="menu-trigger" aria-label={label} title={title} aria-haspopup="menu"
        aria-expanded={open} data-value={value ?? ""} disabled={disabled} onClick={() => setOpen((o) => !o)}
      >
        {trigger}
        <svg className="menu-caret" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2.4} strokeLinecap="round" aria-hidden><path d="M6 15l6-6 6 6" /></svg>
      </button>
      {open && (
        <div className={`menu-pop ${align} ${side}`} role="menu" aria-label={label} ref={list}>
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
                setOpen(false);
              }}
            >
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" aria-hidden><circle cx="11" cy="11" r="6.5" /><path d="M20 20l-4.2-4.2" /></svg>
              <input aria-label={search.placeholder} placeholder={search.placeholder} value={query} onChange={(e) => setQuery(e.target.value)} />
            </form>
          ) : !hideTitle && <div className="menu-title">{label}</div>}
          <div className="menu-list">
          {shown.length === 0 && <div className="menu-empty">{search?.onSubmit ? "Enter para usar este nome de modelo" : "Nada encontrado"}</div>}
          {shown.map((o) => (
            <button
              key={o.value} type="button" role="menuitemradio" data-v={o.value} aria-checked={o.value === value} aria-label={o.label}
              className={`menu-item ${o.tone ?? ""}`} onClick={() => { onChange(o.value); setOpen(false); }}
            >
              {o.icon && <span className="menu-item-icon">{o.icon}</span>}
              <span className="menu-item-text">
                <span className="menu-item-label">{o.label}</span>
                {o.hint && <span className="menu-item-hint">{o.hint}</span>}
              </span>
              <svg className="menu-check" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2.2} strokeLinecap="round" strokeLinejoin="round" aria-hidden><path d="M5 12.5l4.5 4.5L19 7.5" /></svg>
            </button>
          ))}
          </div>
          {footer?.(() => setOpen(false))}
        </div>
      )}
    </div>
  );
}
