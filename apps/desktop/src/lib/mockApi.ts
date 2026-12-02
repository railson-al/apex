import type { Api } from "./api";
import type { DaemonNotification } from "./protocol";

/** Api falsa para testes: responde por método e permite emitir notificações. */
export function mockApi(handlers: Record<string, (params: any) => unknown>) {
  const listeners = new Set<(n: DaemonNotification) => void>();
  const calls: { method: string; params: unknown }[] = [];
  const api: Api = {
    async call<T>(method: string, params: unknown = null) {
      calls.push({ method, params });
      const h = handlers[method];
      if (!h) throw new Error(`sem handler: ${method}`);
      return (await h(params)) as T;
    },
    onNotification(cb) {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
  };
  return { api, calls, emit: (n: DaemonNotification) => listeners.forEach((l) => l(n)) };
}
