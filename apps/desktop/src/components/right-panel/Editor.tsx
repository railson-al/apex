import { useEffect, useMemo, useRef, useState } from "react";
import CodeMirror from "@uiw/react-codemirror";
import { apexEditorTheme } from "../../lib/editorTheme";
import { usePrefs } from "../../lib/prefs";
import { useTheme } from "../../lib/theme";
import { EditorView } from "@codemirror/view";
import { languages } from "@codemirror/language-data";
import { LanguageDescription, type LanguageSupport } from "@codemirror/language";
import { useApi } from "../../lib/api";
import { M } from "../../lib/protocol";
import { confirmDiscard, setDirty } from "../../lib/unsaved";
import { Icon } from "../common/Icon";

/** Editor de um arquivo. Monte com `key={root + path}` para isolar estado por arquivo. */
export function Editor({ root, path, onClose }: { root: string; path: string; onClose: () => void }) {
  const api = useApi();
  const [original, setOriginal] = useState<string | null>(null);
  const [value, setValue] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const [lang, setLang] = useState<LanguageSupport | null>(null);
  const valueRef = useRef(value);
  valueRef.current = value;

  useEffect(() => {
    let cancelled = false;
    setOriginal(null);
    setLang(null);
    api.call<string>(M.FS_READ, { root, path }).then(
      (c) => { if (!cancelled) { setOriginal(c); setValue(c); setErr(null); } },
      (e) => { if (!cancelled) setErr(String(e)); },
    );
    const desc = LanguageDescription.matchFilename(languages, path);
    desc?.load().then((l) => { if (!cancelled) setLang(l); }, () => {});
    return () => { cancelled = true; };
  }, [api, root, path]);

  const dirty = original !== null && value !== original;
  const dirtyKey = `${root}:${path}`;
  useEffect(() => setDirty(dirtyKey, dirty), [dirtyKey, dirty]);
  useEffect(() => () => setDirty(dirtyKey, false), [dirtyKey]);
  const theme = useTheme();
  const { editorFontSize, editorWrap, editorLineNumbers } = usePrefs();
  const extensions = useMemo(
    () => [EditorView.contentAttributes.of({ "aria-label": `Editor: ${path}` }), ...(lang ? [lang] : []), ...(editorWrap ? [EditorView.lineWrapping] : [])],
    [lang, path, editorWrap],
  );

  async function save() {
    if (original === null) return;
    const content = valueRef.current;
    try {
      await api.call(M.FS_WRITE, { root, path, content });
      setOriginal(content);
    } catch (e) {
      setErr(String(e));
    }
  }

  async function close() {
    if (dirty && !(await confirmDiscard({ body: `As alterações não salvas em ${path} serão perdidas.` }))) return;
    setDirty(dirtyKey, false);
    onClose();
  }

  return (
    <div className="editor" onKeyDown={(e) => { if (e.key === "s" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); void save(); } }}>
      <div className="editor-bar">
        <Icon name="file" size={14} />
        <span className="label">
          <span className="editor-name">{path.split("/").pop()}</span>
          <span className="editor-dir">{path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : ""}</span>
        </span>
        {dirty && <span className="dirty-dot" title="Alterações não salvas" />}
        <button className="save-btn" onClick={save} disabled={!dirty} title="Salvar (Ctrl+S)">Salvar</button>
        <button className="pane-btn" onClick={() => void close()} aria-label="Fechar arquivo" data-tip="Fechar"><Icon name="close" size={14} /></button>
      </div>
      {err && <div className="error" role="alert">{err}</div>}
      {original !== null && (
        <CodeMirror
          value={value} onChange={setValue} theme={apexEditorTheme[theme]} extensions={extensions} height="100%" className="cm"
          style={{ fontSize: editorFontSize }} basicSetup={{ lineNumbers: editorLineNumbers }}
        />
      )}
    </div>
  );
}
