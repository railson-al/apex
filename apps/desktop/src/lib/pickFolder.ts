/** Abre o seletor nativo de pastas. Retorna `null` se cancelado ou fora do Tauri. */
export async function pickFolder(): Promise<string | null> {
  if (!("__TAURI_INTERNALS__" in window)) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const dir = await open({ directory: true, multiple: false, title: "Importar projeto" });
  return typeof dir === "string" ? dir : null;
}
