import { createContext, useContext, type ReactNode } from "react";
import type { DaemonNotification } from "./protocol";

export interface Api {
  call<T = unknown>(method: string, params?: unknown): Promise<T>;
  onNotification(cb: (n: DaemonNotification) => void): () => void;
}

export const tauriApi: Api = {
  async call<T>(method: string, params: unknown = null): Promise<T> {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<T>("rpc", { method, params });
  },
  onNotification(cb) {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    import("@tauri-apps/api/event")
      .then(({ listen }) => listen<DaemonNotification>("asaf://notification", (e) => cb(e.payload)))
      .then((u) => {
        if (cancelled) u();
        else unlisten = u;
      })
      .catch((e) => console.error("falha ao assinar notificações do asafd", e));
    return () => {
      cancelled = true;
      unlisten?.();
    };
  },
};

const Ctx = createContext<Api | null>(null);

export function ApiProvider({ api, children }: { api: Api; children: ReactNode }) {
  return <Ctx.Provider value={api}>{children}</Ctx.Provider>;
}

export function useApi(): Api {
  const a = useContext(Ctx);
  if (!a) throw new Error("ApiProvider ausente");
  return a;
}
