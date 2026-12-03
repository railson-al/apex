import { useEffect, useState } from "react";
import { useApi, type ConnectionState } from "../../lib/api";

/** Faixa visível enquanto o app está sem conexão com o asafd. */
export function ConnectionBanner() {
  const api = useApi();
  const [s, setS] = useState<ConnectionState>({ connected: true, error: null });
  useEffect(() => api.onConnection(setS), [api]);
  // Antes da 1ª conexão sem erro (inicialização normal) não há o que avisar.
  if (s.connected || !s.error) return null;
  return (
    <div className="conn-banner" role="status">
      <strong>Reconectando ao asafd…</strong> <span className="small">{s.error}</span>
    </div>
  );
}
