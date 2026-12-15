import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useApi } from "../../lib/api";
import { M, type AgentKind, type AgentLimits, type AgentStatus, type AgentUsageHistory, type LimitWindow } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";
import { AGENT_META, AgentIcon } from "../common/AgentIcon";

/** Intervalo de atualização dos limites (o daemon guarda cache de 2 min). */
const LIMITS_POLL_MS = 2 * 60_000;

export function AgentsStatus({ compact = false }: { compact?: boolean } = {}) {
  const api = useApi();
  const st = useAsync(() => api.call<AgentStatus[]>(M.AGENT_STATUS), [api]);
  const limits = useAsync(() => api.call<AgentLimits[]>(M.AGENT_LIMITS), [api]);
  const [open, setOpen] = useState<AgentKind | null>(null);
  const reloadLimits = limits.reload;

  useEffect(() => {
    const t = setInterval(() => void reloadLimits(), LIMITS_POLL_MS);
    return () => clearInterval(t);
  }, [reloadLimits]);

  function refresh() {
    void st.reload();
    void api.call<AgentLimits[]>(M.AGENT_LIMITS, { force: true }).then(limits.setData, () => {});
  }

  const byAgent = new Map(limits.data?.map((l) => [l.agent, l]));
  // só o que está instalado e com login: o resto só ocuparia espaço
  const active = st.data?.filter((a) => a.installed && a.logged_in !== false);

  if (compact) {
    return (
      <ul className="rail-col" aria-label="Assinaturas">
        {active?.map((a) => {
          const l = byAgent.get(a.agent);
          if (l && (l.five_hour || l.weekly)) {
            return (
              <SubscriptionRow
                key={a.agent} compact status={a} limits={l} open={open === a.agent}
                onToggle={() => setOpen((o) => (o === a.agent ? null : a.agent))} onClose={() => setOpen(null)}
              />
            );
          }
          const name = AGENT_META[a.agent].name;
          return (
            <li key={a.agent} className="rail-icon static" tabIndex={0} aria-label={name} data-side-tip={name}>
              <AgentIcon agent={a.agent} size={16} />
            </li>
          );
        })}
      </ul>
    );
  }

  return (
    <section className="section">
      <header className="section-title">
        Assinaturas <button className="ghost" onClick={refresh} aria-label="Atualizar assinaturas">↻</button>
      </header>
      {st.error && <div className="error" role="alert">{st.error}</div>}
      <ul className="agents">
        {active?.length === 0 && <li className="muted small">Nenhuma assinatura ativa</li>}
        {active?.map((a) => {
          const l = byAgent.get(a.agent);
          if (l && (l.five_hour || l.weekly)) {
            return (
              <SubscriptionRow
                key={a.agent} status={a} limits={l} open={open === a.agent}
                onToggle={() => setOpen((o) => (o === a.agent ? null : a.agent))} onClose={() => setOpen(null)}
              />
            );
          }
          return (
            <li key={a.agent} className="agent">
              <span className="dot on" />
              <span className="agent-name">{AGENT_META[a.agent].name}</span>
              <span className="muted small" title={l?.error ?? undefined}>
                {`${fmt(a.usage.input_tokens + a.usage.output_tokens)} tokens · ${a.usage.turns} turnos${a.usage.cost_usd ? ` · $${a.usage.cost_usd.toFixed(2)}` : ""}`}
              </span>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function SubscriptionRow({ status, limits, open, onToggle, onClose, compact = false }: {
  status: AgentStatus; limits: AgentLimits; open: boolean; onToggle: () => void; onClose: () => void; compact?: boolean;
}) {
  const btn = useRef<HTMLButtonElement>(null);
  const name = AGENT_META[status.agent].name;
  const five = left(limits.five_hour);
  const week = left(limits.weekly);
  const summary = [five !== null && `5h ${pct(five)}`, week !== null && `sem. ${pct(week)}`].filter(Boolean).join(" · ");
  if (compact) {
    return (
      <li>
        <button
          ref={btn} type="button" className="rail-icon rings-btn" aria-expanded={open} aria-haspopup="dialog"
          aria-label={`Limites de ${name}`} data-side-tip={open ? undefined : `${name} · ${summary}`} onClick={onToggle}
        >
          <LimitRings agent={status.agent} five={five} week={week} />
        </button>
        {open && <LimitsPopover anchor={btn} status={status} limits={limits} onClose={onClose} />}
      </li>
    );
  }
  return (
    <li className="agent sub-row">
      <button
        ref={btn} type="button" className="sub-trigger" aria-expanded={open} aria-haspopup="dialog"
        aria-label={`Limites de ${name}`} onClick={onToggle}
      >
        <LimitRings agent={status.agent} five={five} week={week} />
        <span className="sub-text">
          <span className="sub-name">{name}{limits.plan && <span className="sub-plan">{planLabel(limits.plan)}</span>}</span>
          <span className="sub-summary">
            {five !== null && <span className={tone(five)}>5h {pct(five)}</span>}
            {five !== null && week !== null && <span className="faint"> · </span>}
            {week !== null && <span className={tone(week)}>sem. {pct(week)}</span>}
            {limits.error && <span className="faint" title={limits.error}> · desatualizado</span>}
          </span>
        </span>
      </button>
      {open && <LimitsPopover anchor={btn} status={status} limits={limits} onClose={onClose} />}
    </li>
  );
}

/** Ícone do agente com dois anéis: externo = semanal, interno = 5h (fração restante). */
export function LimitRings({ agent, five, week, size = 34 }: { agent: AgentKind; five: number | null; week: number | null; size?: number }) {
  const ring = (r: number, frac: number | null, cls: string) => {
    const c = 2 * Math.PI * r;
    return (
      <>
        <circle className="ring-track" cx={size / 2} cy={size / 2} r={r} />
        {frac !== null && (
          <circle
            className={`ring ${cls}`} cx={size / 2} cy={size / 2} r={r}
            strokeDasharray={`${c * Math.max(0, Math.min(1, frac))} ${c}`}
          />
        )}
      </>
    );
  };
  return (
    <span className="limit-rings" style={{ width: size, height: size }}>
      <svg className="rings" width={size} height={size} aria-hidden>
        {ring(size / 2 - 2, week, "week")}
        {ring(size / 2 - 6, five, "five")}
      </svg>
      <AgentIcon agent={agent} size={Math.round(size * 0.4)} />
    </span>
  );
}

function LimitsPopover({ anchor, status, limits, onClose }: {
  anchor: React.RefObject<HTMLButtonElement | null>; status: AgentStatus; limits: AgentLimits; onClose: () => void;
}) {
  const api = useApi();
  const pop = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const [details, setDetails] = useState(false);
  const [history, setHistory] = useState<AgentUsageHistory | null>(null);
  const [histErr, setHistErr] = useState<string | null>(null);
  const now = Date.now() / 1000;

  // ao lado do trilho de navegação (não do botão, que fica dentro dele). Abre
  // para baixo a partir do gatilho; perto do rodapé, alinha a base do popover
  // à base do gatilho para subir. Nunca sai da janela.
  useLayoutEffect(() => {
    const place = () => {
      const a = anchor.current?.getBoundingClientRect();
      const h = pop.current?.offsetHeight ?? 0;
      if (!a) return;
      const side = anchor.current?.closest(".nav-rail")?.getBoundingClientRect().right ?? a.right;
      const fitsBelow = a.top + h <= window.innerHeight - 8;
      const top = fitsBelow ? Math.max(8, a.top - 8) : Math.max(8, a.bottom - h);
      setPos({ left: side + 10, top });
    };
    place();
    window.addEventListener("resize", place);
    return () => window.removeEventListener("resize", place);
  }, [anchor, details, history]);

  // só dá para focar depois de posicionado (antes está com visibility: hidden)
  const placed = pos !== null;
  useEffect(() => { if (placed) pop.current?.focus(); }, [placed]);

  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      const t = e.target as Node;
      if (!pop.current?.contains(t) && !anchor.current?.contains(t)) onClose();
    };
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { onClose(); anchor.current?.focus(); } };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => { document.removeEventListener("mousedown", onDown); document.removeEventListener("keydown", onKey); };
  }, [anchor, onClose]);

  useEffect(() => {
    if (!details || history) return;
    let live = true;
    api.call<AgentUsageHistory>(M.AGENT_USAGE_HISTORY, { agent: status.agent })
      .then((h) => live && setHistory(h), (e) => live && setHistErr(String(e)));
    return () => { live = false; };
  }, [api, details, history, status.agent]);

  const name = AGENT_META[status.agent].name;
  return (
    <div
      ref={pop} className="limits-pop" role="dialog" tabIndex={-1} aria-label={`Limites de ${name}`}
      style={pos ? { left: pos.left, top: pos.top } : { visibility: "hidden" }}
    >
      <header className="limits-head">
        <span className="limits-title">{name} · Assinatura</span>
        {limits.plan && <span className="limits-plan">{planLabel(limits.plan)}</span>}
      </header>
      <div className="limits-legend">
        <span><i className="lg week" /> Semanal · externo</span>
        <span><i className="lg five" /> 5h · interno</span>
      </div>
      {limits.five_hour && <WindowBlock label="5h" w={limits.five_hour} now={now} />}
      {limits.weekly && <WindowBlock label="Semanal" w={limits.weekly} now={now} />}
      {limits.error && (
        <div className="warn-text small" role="status">
          {limits.updated_at ? `Última leitura ${ago(now - limits.updated_at)} · ` : ""}{limits.error}
        </div>
      )}
      {!limits.error && limits.agent === "codex" && limits.updated_at && (
        <div className="faint small">Lido da última sessão · {ago(now - limits.updated_at)}</div>
      )}

      <button type="button" className="limits-details-toggle" aria-expanded={details} onClick={() => setDetails((d) => !d)}>
        <svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={2.6} strokeLinecap="round" aria-hidden>
          <path d={details ? "M6 9l6 6 6-6" : "M9 6l6 6-6 6"} />
        </svg>
        Detalhes
      </button>
      {details && (
        <div className="limits-history">
          {histErr && <div className="error small" role="alert">{histErr}</div>}
          {!history && !histErr && <div className="muted small">Lendo os logs locais…</div>}
          {history?.error && <div className="error small" role="alert">{history.error}</div>}
          {history?.periods.map((p) => (
            <div key={p.label} className="limits-period">
              <div className="limits-line">
                <span className="limits-label">{p.label}</span>
                <span className="small">{tokens(p.tokens)} tokens</span>
              </div>
              <div className="faint small">{p.sessions} {p.sessions === 1 ? "sessão recente" : "sessões recentes"}</div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

function WindowBlock({ label, w, now }: { label: string; w: LimitWindow; now: number }) {
  const p = pace(w, now);
  const rem = 1 - w.used_percent / 100;
  return (
    <div className="limits-window">
      <div className="limits-line">
        <span><span className="limits-label">{label}</span> <span className="limits-left">{pct(rem)} livre</span></span>
        <span className="muted small">{w.resets_at ? `Reinicia em ${dur(w.resets_at - now)}` : "Janela ociosa"}</span>
      </div>
      <div
        className={`limits-bar ${tone(rem)}`} role="meter" aria-label={`${label}: ${pct(rem)} livre`}
        aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(rem * 100)}
      >
        <span className="limits-fill" style={{ width: `${rem * 100}%` }} />
        {p && <span className="limits-marker" style={{ left: `${(1 - p.elapsed) * 100}%` }} title="Ritmo esperado" />}
      </div>
      {p && (
        <div className="limits-line small">
          <span className={p.deficit > 0.005 ? "warn-text" : "faint"}>
            {p.deficit > 0.005 ? `${pct(p.deficit)} acima do ritmo` : `${pct(-p.deficit)} de folga`}
          </span>
          <span className="faint">{p.runsOut !== null ? `Esgota em ${dur(p.runsOut)}` : "Dura até reiniciar"}</span>
        </div>
      )}
    </div>
  );
}

/**
 * Ritmo de consumo na janela: `elapsed` = fração do tempo já passada,
 * `deficit` = uso acima do linear, `runsOut` = segundos até 100% no ritmo atual
 * (`null` se dura até o reinício).
 */
export function pace(w: LimitWindow, now: number) {
  if (!w.resets_at || w.window_minutes <= 0) return null;
  const total = w.window_minutes * 60;
  const elapsedS = Math.max(0, Math.min(total, total - (w.resets_at - now)));
  const elapsed = elapsedS / total;
  const used = w.used_percent / 100;
  let runsOut: number | null = null;
  if (used >= 1) runsOut = 0;
  else if (used > 0 && elapsedS > 0) {
    const t = ((1 - used) * elapsedS) / used;
    if (t < w.resets_at - now) runsOut = t;
  }
  return { elapsed, deficit: used - elapsed, runsOut };
}

const left = (w: LimitWindow | null) => (w ? 1 - w.used_percent / 100 : null);
const pct = (f: number) => `${Math.round(f * 100)}%`;
const tone = (rem: number) => (rem <= 0.1 ? "crit" : rem <= 0.3 ? "low" : "ok");
const planLabel = (p: string) => p.charAt(0).toUpperCase() + p.slice(1);

/** Duração compacta: "3d 19h", "3h 41m", "59m". */
export function dur(s: number) {
  s = Math.max(0, Math.round(s));
  const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.floor((s % 3600) / 60);
  if (d) return `${d}d ${h}h`;
  if (h) return `${h}h ${m}m`;
  return `${Math.max(m, s > 0 ? 1 : 0)}m`;
}

function ago(s: number) {
  return s < 60 ? "agora" : `há ${dur(s)}`;
}

/** Tokens em pt-BR: "950", "12 mil", "26 mi", "3,1 bi". */
export function tokens(n: number) {
  const f = (v: number, u: string) => `${v >= 10 ? Math.round(v) : v.toFixed(1).replace(".", ",").replace(",0", "")} ${u}`;
  if (n >= 1e9) return f(n / 1e9, "bi");
  if (n >= 1e6) return f(n / 1e6, "mi");
  if (n >= 1e3) return f(n / 1e3, "mil");
  return String(n);
}

function fmt(n: number) {
  return n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n);
}
