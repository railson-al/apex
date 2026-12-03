/** RAM total do app (shell + webview + daemon), em bytes; `null` fora do Tauri ou se indisponível. */
export async function readAppMemory(): Promise<number | null> {
  if (!("__TAURI_INTERNALS__" in window)) return null;
  const { invoke } = await import("@tauri-apps/api/core");
  const r = await invoke<{ bytes: number | null }>("app_memory");
  return r.bytes;
}

export function formatBytes(n: number): string {
  if (n >= 1024 ** 3) return `${(n / 1024 ** 3).toFixed(2)} GB`;
  return `${Math.round(n / 1024 ** 2)} MB`;
}
