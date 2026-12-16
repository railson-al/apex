export type SettingsSection = "general" | "appearance" | "agents" | "pipeline" | "editor" | "subscriptions" | "shortcuts" | "about";

const EVENT = "apex:open-settings";

/** Abre a página de configurações de qualquer lugar do app. */
export function openSettings(section: SettingsSection) {
  window.dispatchEvent(new CustomEvent<SettingsSection>(EVENT, { detail: section }));
}

export function onOpenSettings(cb: (s: SettingsSection) => void): () => void {
  const l = (e: Event) => cb((e as CustomEvent<SettingsSection>).detail);
  window.addEventListener(EVENT, l);
  return () => window.removeEventListener(EVENT, l);
}
