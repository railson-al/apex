import type { Api, ConnectionState } from "../lib/api";
import type { DaemonNotification } from "../lib/protocol";

/** Api falsa para testes: responde por método e permite emitir notificações. */
export function mockApi(handlers: Record<string, (params: any) => unknown>) {
  const listeners = new Set<(n: DaemonNotification) => void>();
  const connListeners = new Set<(s: ConnectionState) => void>();
  let conn: ConnectionState = { connected: true, error: null };
  const calls: { method: string; params: unknown }[] = [];
  const api: Api = {
    async call<T>(method: string, params: unknown = null) {
      calls.push({ method, params });
      const h = handlers[method];
      if (!h) throw new Error(`sem handler: ${method}`);
      return (await h(params)) as T;
    },
    onConnection(cb) {
      connListeners.add(cb);
      cb(conn);
      return () => connListeners.delete(cb);
    },
    onNotification(cb) {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
  };
  return {
    api,
    calls,
    emit: (n: DaemonNotification) => listeners.forEach((l) => l(n)),
    setConnection: (s: ConnectionState) => {
      conn = s;
      connListeners.forEach((l) => l(s));
    },
  };
}
