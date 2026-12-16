import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { tabEdge } from "../../lib/focus";
import { AGENT_CAPS, effortsFor, useAgentModels } from "../../lib/agentCaps";
import { isFavorite, toggleFavorite, usePrefs } from "../../lib/prefs";
import { AGENTS, type AgentKind, type Effort, type ModelInfo } from "../../lib/protocol";
import { AgentIcon, AGENT_META } from "../common/AgentIcon";
import { Icon } from "../common/Icon";

type Tab = AgentKind | "favorites";
interface Row { agent: AgentKind; value: string; label: string; hint?: string }

export interface ModelPickerProps {
  /** Nome acessível do gatilho e do popover. */
  label: string;
  agent: AgentKind;
  model: string | null | undefined;
  effort: Effort | null | undefined;
  /** Assinaturas que podem ser escolhidas; as outras aparecem desabilitadas, com `lockedHint`. */
  agents?: AgentKind[];
  lockedHint?: string;
  /** Linha "sem modelo definido" (valor vazio). */
  defaultOption: { label: string; hint: string };
  onPick: (agent: AgentKind, model: string | null, models: ModelInfo[]) => void;
  onEffort: (e: Effort | null) => void;
  effortLabel?: string;
  /** Opção extra que limpa o esforço (ex.: "Herdar"). */
  effortDefault?: string;
  trigger: ReactNode;
  title?: string;
  footer?: ReactNode;
  onManage?: () => void;
  disabled?: boolean;
  className?: string;
}

/**
 * Seletor de modelo em três colunas: assinaturas, modelos (com busca e
 * favoritos) e esforço. Fica num portal com posição fixa para não ser cortado
 * por diálogos e painéis com rolagem.
 */
export function ModelPicker(props: ModelPickerProps) {
  const [open, setOpen] = useState(false);
  const btn = useRef<HTMLButtonElement>(null);
  const close = (refocus: boolean) => { setOpen(false); if (refocus) btn.current?.focus(); };
  return (
    <div className={`model-menu ${props.className ?? ""}`}>
      <button
        ref={btn} type="button" className="menu-trigger" aria-label={props.label} title={props.title} aria-haspopup="dialog"
        aria-expanded={open} data-value={props.model ?? ""} disabled={props.disabled} onClick={() => setOpen((o) => !o)}
      >
        {props.trigger}
        <svg className="menu-caret" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2.4} strokeLinecap="round" aria-hidden><path d="M6 15l6-6 6 6" /></svg>
      </button>
      {open && !props.disabled && createPortal(<Popover {...props} anchor={btn} close={close} />, document.body)}
    </div>
  );
}

function Popover({
  label, agent, model, effort, agents = AGENTS, lockedHint, defaultOption, onPick, onEffort,
  effortLabel = "Esforço", effortDefault, footer, onManage, anchor, close,
}: ModelPickerProps & { anchor: React.RefObject<HTMLButtonElement | null>; close: (refocus: boolean) => void }) {
  const pop = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const prefs = usePrefs();
  const panelId = useId();
  const [tab, setTab] = useState<Tab>(() => (model && isFavorite(prefs, agent, model) ? "favorites" : agent));
  const [query, setQuery] = useState("");
  const shownAgent = tab === "favorites" ? agent : tab;
  const tabModels = useAgentModels(shownAgent);
  const models = useAgentModels(agent);
  const selected = models.find((m) => m.id === model);
  const efforts = effortsFor(agent, selected);
  const free = tab !== "favorites" && AGENT_CAPS[tab].freeModel;

  const rows: Row[] = tab === "favorites"
    ? prefs.favorites.filter((f) => agents.includes(f.agent)).map((f) => ({ agent: f.agent, value: f.model, label: f.label, hint: AGENT_META[f.agent].name }))
    : [
      { agent: tab, value: "", ...defaultOption },
      ...tabModels.map((m) => ({ agent: tab, value: m.id, label: m.label, hint: m.description ?? (m.label !== m.id ? m.id : undefined) })),
      // modelo salvo que a CLI deixou de listar: mantém visível em vez de trocar calado
      ...(model && tab === agent && !selected ? [{ agent: tab, value: model, label: model }] : []),
    ];
  const q = query.trim().toLowerCase();
  const shown = q ? rows.filter((r) => [r.label, r.hint, r.value].some((t) => t?.toLowerCase().includes(q))) : rows;
  const isCurrent = (r: Row) => r.agent === agent && r.value === (model ?? "");

  function pick(a: AgentKind, m: string | null) {
    onPick(a, m, a === agent ? models : a === shownAgent ? tabModels : []);
    close(true);
  }

  // ancorado ao gatilho: acima se couber (composer), senão abaixo; nunca sai da janela
  useLayoutEffect(() => {
    const place = () => {
      const el = pop.current;
      const a = anchor.current?.getBoundingClientRect();
      if (!el || !a) return;
      const gap = 8;
      const above = a.top - gap - el.offsetHeight;
      const below = a.bottom + gap;
      const top = above >= gap ? above : Math.min(below, window.innerHeight - el.offsetHeight - gap);
      // encosta no lado do gatilho mais próximo da borda
      const left = a.left + a.width / 2 > window.innerWidth / 2 ? a.right - el.offsetWidth : a.left;
      el.style.top = `${Math.max(gap, top)}px`;
      el.style.left = `${Math.max(gap, Math.min(left, window.innerWidth - el.offsetWidth - gap))}px`;
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => { window.removeEventListener("resize", place); window.removeEventListener("scroll", place, true); };
  }, [anchor]);

  useEffect(() => input.current?.focus(), [tab]);

  const closeRef = useRef(close);
  closeRef.current = close;
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node;
      if (!pop.current?.contains(t) && !anchor.current?.contains(t)) closeRef.current(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [anchor]);

  function onKey(e: React.KeyboardEvent) {
    if (e.defaultPrevented) return; // já tratado por um menu interno
    if (e.key === "Escape") { e.preventDefault(); close(true); return; }
    if (e.key === "Tab") {
      // um diálogo por trás não pode prender o Tab que é daqui
      e.stopPropagation();
      if (tabEdge(e, pop.current)) { e.preventDefault(); close(true); }
      return;
    }
    if ((e.ctrlKey || e.metaKey) && /^[1-9]$/.test(e.key)) {
      e.preventDefault();
      const r = shown[Number(e.key) - 1];
      if (r) pick(r.agent, r.value || null);
      return;
    }
    const active = document.activeElement as HTMLElement;
    const group = active.closest<HTMLElement>("[data-arrows]") ?? (active === input.current ? pop.current?.querySelector<HTMLElement>('[data-arrows="models"]') : null);
    if (!group) return;
    if (group.dataset.arrows === "models") {
      const row = active.closest(".mp-row");
      if (e.key === "ArrowRight" && active.matches(".mp-item")) { e.preventDefault(); row?.querySelector<HTMLElement>(".mp-star")?.focus(); return; }
      if (e.key === "ArrowLeft" && active.matches(".mp-star")) { e.preventDefault(); row?.querySelector<HTMLElement>(".mp-item")?.focus(); return; }
    }
    if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) return;
    const inSearch = active === input.current;
    if (inSearch && (e.key === "Home" || e.key === "End") && query) return; // cursor do texto
    const items = Array.from(group.querySelectorAll<HTMLElement>("[data-item]:not(:disabled)"));
    if (!items.length) return;
    e.preventDefault();
    const at = active.matches(".mp-star") ? active.closest(".mp-row")!.querySelector<HTMLElement>(".mp-item")! : active;
    const i = items.indexOf(at);
    if (e.key === "Home") return items[0].focus();
    if (e.key === "End") return items[items.length - 1].focus();
    if (e.key === "ArrowDown") return items[(i + 1) % items.length].focus();
    if (i === 0 && group.dataset.arrows === "models") return input.current?.focus();
    items[i <= 0 ? items.length - 1 : i - 1].focus();
  }

  function submit(e: React.FormEvent) {
    e.preventDefault();
    e.stopPropagation(); // o portal ainda borbulha para um <form> pai no React
    const text = query.trim();
    if (!text) return;
    const hit = shown.find((r) => r.value === text || r.label.toLowerCase() === text.toLowerCase()) ?? (free ? undefined : shown[0]);
    if (hit) pick(hit.agent, hit.value || null);
    else if (free) pick(tab, text);
  }

  const tabButton = (value: Tab, name: string, icon: ReactNode, locked = false) => (
    <button
      key={value} type="button" role="tab" data-item aria-label={name} aria-selected={tab === value} aria-controls={panelId}
      tabIndex={tab === value ? 0 : -1} disabled={locked} title={locked ? lockedHint : name} className="mp-tab"
      onClick={() => { setTab(value); setQuery(""); }}
    >{icon}</button>
  );
  const hasCurrent = shown.some(isCurrent);
  const effortRows = [...(effortDefault ? [{ value: null, label: effortDefault }] : []), ...efforts];
  const effortAt = effortRows.findIndex((e) => e.value === (effort ?? null));

  return (
    <div className="mp" role="dialog" aria-label={label} ref={pop} onKeyDown={onKey}>
      <div className="mp-cols">
        <div className="mp-rail">
          <div className="mp-tabs" role="tablist" aria-label="Assinaturas" aria-orientation="vertical" data-arrows="tabs">
            {tabButton("favorites", "Favoritos", <Icon name="star" size={18} className="mp-fav-icon" />)}
            <span className="mp-rail-sep" />
            {AGENTS.map((a) => tabButton(a, AGENT_META[a].name, <AgentIcon agent={a} size={18} />, !agents.includes(a)))}
          </div>
          {onManage && (
            <button type="button" className="mp-tab" aria-label="Configurar agentes" title="Configurar agentes" onClick={() => { close(false); onManage(); }}>
              <Icon name="settings" size={17} />
            </button>
          )}
        </div>

        <div className="mp-models" id={panelId} role="tabpanel" aria-label={tab === "favorites" ? "Favoritos" : AGENT_META[tab].name}>
          <form className="mp-search" onSubmit={submit}>
            <Icon name="search" size={16} />
            <input ref={input} aria-label="Buscar modelos…" placeholder="Buscar modelos…" value={query} onChange={(e) => setQuery(e.target.value)} />
          </form>
          <div className="mp-list" role="menu" aria-label={label} data-arrows="models">
            {shown.length === 0 && (
              <p className="mp-empty">
                {free ? "Enter para usar este nome de modelo"
                  : tab === "favorites" && !q ? "Nenhum favorito ainda. Use a estrela ao lado de um modelo." : "Nada encontrado"}
              </p>
            )}
            {shown.map((r, i) => {
              const fav = isFavorite(prefs, r.agent, r.value);
              const current = isCurrent(r);
              return (
                <div key={`${r.agent}:${r.value}`} role="none" className="mp-row">
                  <button
                    type="button" role="menuitemradio" data-item data-v={r.value} aria-checked={current} aria-label={r.label} title={r.hint}
                    tabIndex={(hasCurrent ? current : i === 0) ? 0 : -1} className="mp-item" onClick={() => pick(r.agent, r.value || null)}
                  >
                    <AgentIcon agent={r.agent} size={16} />
                    <span className="mp-item-label">{r.label}</span>
                    {current && <Icon name="check" size={14} className="mp-check" />}
                    {i < 9 && <kbd aria-hidden>Ctrl+{i + 1}</kbd>}
                  </button>
                  {r.value && (
                    <button
                      type="button" tabIndex={-1} className="mp-star" aria-pressed={fav}
                      aria-label={fav ? `Remover ${r.label} dos favoritos` : `Favoritar ${r.label}`}
                      onClick={() => toggleFavorite({ agent: r.agent, model: r.value, label: r.label })}
                    ><Icon name="star" size={14} /></button>
                  )}
                </div>
              );
            })}
          </div>
        </div>

        <div className="mp-effort">
          <div className="mp-effort-head">
            <span>Esforço</span>
            <span className="mp-effort-model">{selected?.label ?? model ?? AGENT_META[agent].name}</span>
          </div>
          {efforts.length > 0 ? (
            <div className="mp-effort-list" role="radiogroup" aria-label={effortLabel} data-arrows="effort">
              {effortRows.map((e, i) => {
                const on = i === effortAt;
                return (
                  <button
                    key={e.value ?? ""} type="button" role="radio" data-item aria-checked={on} className="mp-item"
                    tabIndex={i === Math.max(0, effortAt) ? 0 : -1} onClick={() => onEffort(e.value)}
                  ><span className="mp-item-label">{e.label}</span>{on && <Icon name="check" size={14} className="mp-check" />}</button>
                );
              })}
            </div>
          ) : <p className="mp-empty">{AGENT_META[agent].name} não permite escolher o esforço.</p>}
        </div>
      </div>
      {footer && <div className="mp-footer">{footer}</div>}
    </div>
  );
}
