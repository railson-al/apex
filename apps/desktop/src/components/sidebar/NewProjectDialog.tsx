import { useState } from "react";
import { useApi } from "../../lib/api";
import { AGENTS, M, type AgentKind, type Project } from "../../lib/protocol";
import { pickFolder } from "../../lib/pickFolder";
import { AGENT_META } from "../common/AgentIcon";
import { Modal } from "../common/Modal";
import { Icon, PROJECT_COLORS, PROJECT_ICONS, projectInk, type IconName } from "../common/Icon";

export function folderName(path: string): string {
  return path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? "";
}

/** Importa uma pasta como projeto, com nome, ícone, cor e agente padrão. */
export function NewProjectDialog({ onClose, onCreated }: { onClose: () => void; onCreated: (p: Project) => void }) {
  const api = useApi();
  const [path, setPath] = useState("");
  const [name, setName] = useState("");
  const [nameEdited, setNameEdited] = useState(false);
  const [icon, setIcon] = useState<IconName>("folder");
  const [color, setColor] = useState(PROJECT_COLORS[0]);
  const [agent, setAgent] = useState<AgentKind | "">("");
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  function changePath(p: string) {
    setPath(p);
    if (!nameEdited) setName(folderName(p));
  }

  async function browse() {
    try {
      const dir = await pickFolder();
      if (dir) changePath(dir);
    } catch (e) {
      setErr(String(e));
    }
  }

  async function create() {
    if (!path.trim() || busy) return;
    setBusy(true);
    try {
      const p = await api.call<Project>(M.PROJECT_ADD, {
        path: path.trim(), name: name.trim() || undefined, icon, color, default_agent: agent || null,
      });
      onCreated(p);
    } catch (e) {
      setErr(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal title="Novo projeto" onClose={onClose} wide>
      {err && <div className="error" role="alert">{err}</div>}
      <label>Pasta
        <div className="row">
          <input value={path} onChange={(e) => changePath(e.target.value)} placeholder="Escolha a pasta do repositório" aria-label="Pasta do projeto" />
          <button className="frosted" onClick={() => void browse()}>Escolher…</button>
        </div>
      </label>
      <label>Nome
        <input value={name} onChange={(e) => { setName(e.target.value); setNameEdited(true); }} placeholder="nome da pasta" />
      </label>
      <fieldset className="picker">
        <legend>Ícone</legend>
        <div className="icon-grid">
          {PROJECT_ICONS.map((i) => (
            <button key={i} type="button" className={`icon-choice ${icon === i ? "active" : ""}`} aria-pressed={icon === i} aria-label={`Ícone ${i}`} onClick={() => setIcon(i)}>
              <Icon name={i} color={projectInk(color)} size={18} />
            </button>
          ))}
        </div>
      </fieldset>
      <fieldset className="picker">
        <legend>Cor</legend>
        <div className="swatches">
          {PROJECT_COLORS.map((c) => (
            <button key={c} type="button" className={`swatch ${color === c ? "active" : ""}`} style={{ background: c }} aria-pressed={color === c} aria-label={`Cor ${c}`} onClick={() => setColor(c)} />
          ))}
        </div>
      </fieldset>
      <label>Modelo de IA padrão
        <select value={agent} onChange={(e) => setAgent(e.target.value as AgentKind | "")}>
          <option value="">padrão do app</option>
          {AGENTS.map((a) => <option key={a} value={a}>{AGENT_META[a].name}</option>)}
        </select>
      </label>
      <div className="row end">
        <button className="ghost" onClick={onClose}>Cancelar</button>
        <button onClick={() => void create()} disabled={!path.trim() || busy}>Importar projeto</button>
      </div>
    </Modal>
  );
}
