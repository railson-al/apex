/** Abre links web no navegador do sistema, preservando a janela do app. */
export async function openExternalUrl(value: string): Promise<void> {
  const url = new URL(value);
  if (!["https:", "http:"].includes(url.protocol)) throw new Error("Link web inválido.");
  if ("__TAURI_INTERNALS__" in window) {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("open_external_url", { url: url.href });
  } else {
    window.open(url.href, "_blank", "noopener,noreferrer");
  }
}
