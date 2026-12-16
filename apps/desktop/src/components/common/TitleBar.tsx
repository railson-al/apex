import { useEffect, useState } from "react";
import type { Window } from "@tauri-apps/api/window";
import { Icon, type IconName } from "./Icon";

/** Onde o painel de threads encaixa as próprias abas (portal). */
export const TABS_SLOT_ID = "titlebar-tabs";

const inTauri = () => "__TAURI_INTERNALS__" in window;

/**
 * Faixa do topo (a janela não tem decoração do sistema): botões da janela sobre
 * a sidebar, abas no meio e o botão do painel direito no fim. As partes vazias
 * arrastam a janela e maximizam com duplo clique.
 */
export function TitleBar({ left, right, onToggleLeft, onToggleRight, rightDisabled = false, tab }: {
  left: boolean; right: boolean; onToggleLeft: () => void; onToggleRight: () => void;
  /** painel direito indisponível na view atual (ex.: Tasks): botão desabilitado */
  rightDisabled?: boolean;
  /** aba fixa da tela atual; sem ela, a faixa fica livre para as abas das threads */
  tab?: { icon: IconName; label: string };
}) {
  const [win, setWin] = useState<Window | null>(null);
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!inTauri()) return;
    let off: (() => void) | undefined;
    let disposed = false;
    import("@tauri-apps/api/window").then(async ({ getCurrentWindow }) => {
      const w = getCurrentWindow();
      const sync = () => w.isMaximized().then(setMaximized, () => {});
      const un = await w.onResized(sync);
      if (disposed) return un();
      off = un;
      setWin(w);
      void sync();
    }).catch((e) => console.error("falha ao ligar a barra de título", e));
    return () => { disposed = true; off?.(); };
  }, []);

  return (
    <header className="titlebar" data-tauri-drag-region>
      <div className={`titlebar-side ${left ? "open" : ""}`} data-tauri-drag-region>
        {win && (
          <div className="win-controls">
            {/* close() passa pelo aviso de alterações não salvas (onCloseRequested) */}
            <button type="button" className="win-btn close" aria-label="Fechar" onClick={() => void win.close()}>
              <Icon name="close" size={9} />
            </button>
            <button type="button" className="win-btn" aria-label="Minimizar" onClick={() => void win.minimize()}>
              <Icon name="minus" size={9} />
            </button>
            <button
              type="button" className="win-btn" aria-label={maximized ? "Restaurar" : "Maximizar"}
              onClick={() => void win.toggleMaximize()}
            >
              <Icon name={maximized ? "restore" : "maximize"} size={9} />
            </button>
          </div>
        )}
        <button
          type="button" className={`title-toggle ${left ? "on" : ""}`} aria-pressed={left}
          aria-label={left ? "Recolher barra lateral esquerda" : "Expandir barra lateral esquerda"} aria-keyshortcuts="Control+B"
          data-tip={left ? "Recolher barra esquerda (Ctrl+B)" : "Expandir barra esquerda (Ctrl+B)"}
          onClick={onToggleLeft}
        >
          <Icon name="sidebar-left" size={18} />
        </button>
      </div>
      <div className="titlebar-tabs" id={TABS_SLOT_ID} data-tauri-drag-region>
        {tab && <div className="win-tab static active" aria-hidden><Icon name={tab.icon} size={16} /><span className="label">{tab.label}</span></div>}
      </div>
      <div className="titlebar-side end" data-tauri-drag-region>
        <button
          type="button" className={`title-toggle tip-end ${right ? "on" : ""}`} aria-pressed={right}
          aria-label={right ? "Recolher barra lateral direita" : "Mostrar barra lateral direita"}
          disabled={rightDisabled} title={rightDisabled ? "Painel lateral disponível no Início" : undefined}
          data-tip={rightDisabled ? "Painel lateral disponível no Início" : right ? "Recolher barra direita" : "Mostrar barra direita"}
          onClick={onToggleRight}
        >
          <Icon name="sidebar-right" size={18} />
        </button>
      </div>
    </header>
  );
}
