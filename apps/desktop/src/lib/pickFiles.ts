/** Abre o seletor nativo de arquivos (múltiplos). Retorna `[]` se cancelado ou fora do Tauri. */
export async function pickFiles(): Promise<string[]> {
  if (!("__TAURI_INTERNALS__" in window)) return [];
  const { open } = await import("@tauri-apps/plugin-dialog");
  const picked = await open({ multiple: true, directory: false, title: "Anexar arquivos" });
  if (Array.isArray(picked)) return picked;
  return typeof picked === "string" ? [picked] : [];
}
