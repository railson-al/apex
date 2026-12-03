import { useApi } from "../../lib/api";
import { M, type AgentStatus } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";

export function AgentsStatus() {
  const api = useApi();
  const st = useAsync(() => api.call<AgentStatus[]>(M.AGENT_STATUS), [api]);
  return (
    <section className="section">
      <header className="section-title">
        Assinaturas <button className="ghost" onClick={() => st.reload()} aria-label="Atualizar assinaturas">↻</button>
      </header>
      {st.error && <div className="error">{st.error}</div>}
      <ul className="agents">
        {st.data?.map((a) => (
          <li key={a.agent} className="agent">
            <span className={`dot ${!a.installed ? "off" : a.logged_in === false ? "warn" : "on"}`} />
            <span className="agent-name">{a.agent}</span>
            <span className="muted small">
              {!a.installed ? "não instalado" : a.logged_in === false ? "sem login" : `${fmt(a.usage.input_tokens + a.usage.output_tokens)} tokens · ${a.usage.turns} turnos${a.usage.cost_usd ? ` · $${a.usage.cost_usd.toFixed(2)}` : ""}`}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function fmt(n: number) {
  return n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n);
}
