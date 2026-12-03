import { useEffect, useState } from "react";
import { useApi, type ConnectionState } from "../../lib/api";
import { M, PROTOCOL_VERSION } from "../../lib/protocol";

/**
 * Faixa de aviso: sem conexão com o asafd, ou conectado a um asafd de outra
 * versão (ex.: um daemon antigo que continuou rodando), o que faria métodos
 * novos falharem com "método desconhecido".
 */
export function ConnectionBanner() {
  const api = useApi();
  const [s, setS] = useState<ConnectionState>({ connected: true, error: null });
  const [daemonVersion, setDaemonVersion] = useState<number | null>(null);
  useEffect(() => api.onConnection(setS), [api]);
  useEffect(() => {
    if (!s.connected) return;
    let alive = true;
    api.call<{ protocol?: number }>(M.PING).then(
      (r) => alive && setDaemonVersion(r.protocol ?? 0),
      () => {},
    );
    return () => { alive = false; };
  }, [api, s.connected]);

  if (s.connected && daemonVersion !== null && daemonVersion !== PROTOCOL_VERSION) {
    return (
      <div className="conn-banner" role="alert">
        <strong>asafd desatualizado</strong>{" "}
        <span className="small">
          protocolo {daemonVersion}, o app espera {PROTOCOL_VERSION}. Encerre o asafd em execução para o app iniciar a versão atual.
        </span>
      </div>
    );
  }
  // Antes da 1ª conexão sem erro (inicialização normal) não há o que avisar.
  if (s.connected || !s.error) return null;
  return (
    <div className="conn-banner" role="status">
      <strong>Reconectando ao asafd…</strong> <span className="small">{s.error}</span>
    </div>
  );
}
