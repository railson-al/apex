import { useEffect, useState } from "react";
import type { Window } from "@tauri-apps/api/window";
import { Icon } from "./Icon";

const inTauri = () => "__TAURI_INTERNALS__" in window;

/**
 * Barra de título própria (a janela não tem decoração do sistema): arrasta a
 * janela, maximiza com duplo clique, traz os botões da janela e os que
 * recolhem as barras laterais.
 */
export function TitleBar({ left, right, onToggleLeft, onToggleRight, leftDisabled = false, rightDisabled = false }: {
  left: boolean; right: boolean; onToggleLeft: () => void; onToggleRight: () => void;
  /** painel esquerdo indisponível na view atual (ex.: Tasks): botão desabilitado */
  leftDisabled?: boolean;
  /** painel direito indisponível na view atual (ex.: Tasks): botão desabilitado */
  rightDisabled?: boolean;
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
      <div className="titlebar-side" data-tauri-drag-region>
        {win && (
          <div className="win-controls">
            {/* close() passa pelo aviso de alterações não salvas (onCloseRequested) */}
            <button type="button" className="win-btn close" aria-label="Fechar" onClick={() => void win.close()}>
              <Icon name="close" size={11} />
            </button>
            <button type="button" className="win-btn" aria-label="Minimizar" onClick={() => void win.minimize()}>
              <Icon name="minus" size={11} />
            </button>
            <button
              type="button" className="win-btn" aria-label={maximized ? "Restaurar" : "Maximizar"}
              onClick={() => void win.toggleMaximize()}
            >
              <Icon name={maximized ? "restore" : "maximize"} size={11} />
            </button>
          </div>
        )}
        <button
          type="button" className={`title-toggle ${left ? "on" : ""}`} aria-pressed={left}
          aria-label={left ? "Recolher barra lateral esquerda" : "Expandir barra lateral esquerda"} aria-keyshortcuts="Control+B"
          disabled={leftDisabled} title={leftDisabled ? "Painel de projetos disponível no Início" : undefined}
          data-tip={leftDisabled ? "Painel de projetos disponível no Início" : left ? "Recolher barra esquerda (Ctrl+B)" : "Expandir barra esquerda (Ctrl+B)"}
          onClick={onToggleLeft}
        >
          <Icon name="sidebar-left" size={15} />
        </button>
      </div>
      <span className="titlebar-title" data-tauri-drag-region>Asaf</span>
      <div className="titlebar-side end" data-tauri-drag-region>
        <button
          type="button" className={`title-toggle tip-end ${right ? "on" : ""}`} aria-pressed={right}
          aria-label={right ? "Recolher barra lateral direita" : "Mostrar barra lateral direita"}
          disabled={rightDisabled} title={rightDisabled ? "Painel lateral disponível no Início" : undefined}
          data-tip={rightDisabled ? "Painel lateral disponível no Início" : right ? "Recolher barra direita" : "Mostrar barra direita"}
          onClick={onToggleRight}
        >
          <Icon name="sidebar-right" size={15} />
        </button>
      </div>
    </header>
  );
}
