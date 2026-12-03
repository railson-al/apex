import { createContext, useContext, type ReactNode } from "react";
import type { DaemonNotification } from "./protocol";

export interface Api {
  call<T = unknown>(method: string, params?: unknown): Promise<T>;
  onNotification(cb: (n: DaemonNotification) => void): () => void;
  /** Estado da conexão com o daemon; chama `cb` já com o estado atual. */
  onConnection(cb: (s: ConnectionState) => void): () => void;
}

export interface ConnectionState { connected: boolean; error: string | null }

function listenTauri<T>(event: string, cb: (payload: T) => void): () => void {
  let unlisten: (() => void) | undefined;
  let cancelled = false;
  import("@tauri-apps/api/event")
    .then(({ listen }) => listen<T>(event, (e) => cb(e.payload)))
    .then((u) => {
      if (cancelled) u();
      else unlisten = u;
    })
    .catch((e) => console.error(`falha ao assinar ${event}`, e));
  return () => {
    cancelled = true;
    unlisten?.();
  };
}

export const tauriApi: Api = {
  async call<T>(method: string, params: unknown = null): Promise<T> {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<T>("rpc", { method, params });
  },
  onConnection(cb) {
    const stop = listenTauri<ConnectionState>("asaf://connection", cb);
    import("@tauri-apps/api/core")
      .then(({ invoke }) => invoke<ConnectionState>("connection_state"))
      .then(cb)
      .catch((e) => console.error("falha ao ler estado da conexão", e));
    return stop;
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

/** Como `useApi`, mas retorna `null` fora de um `ApiProvider`. */
export function useOptionalApi(): Api | null {
  return useContext(Ctx);
}

export function useApi(): Api {
  const a = useContext(Ctx);
  if (!a) throw new Error("ApiProvider ausente");
  return a;
}
