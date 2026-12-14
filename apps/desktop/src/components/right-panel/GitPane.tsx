import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from "react";
import { useApi } from "../../lib/api";
import { M, type Commit, type FileChange, type RepoStatus } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";
import { useStored } from "../../hooks/useStored";
import { useOpenFile } from "../../lib/openFile";
import { ActionMenu } from "../common/ActionMenu";
import { ConfirmDialog, type Confirmation } from "../common/ConfirmDialog";
import { FileTypeIcon } from "../common/FileTypeIcon";
import { Icon, type IconName } from "../common/Icon";
import { GitGraph } from "./GitGraph";
import { PaneHeader } from "./PaneHeader";

type Side = "staged" | "unstaged" | "conflict";
type Sel = { path: string; side: Side } | null;

/** Agentes e terminal mexem no repositório a qualquer momento. */
const POLL_MS = 4_000;
/** Linhas mostradas por grupo antes de "Mostrar mais". */
const PAGE = 200;

/** Letra, tom e nome de um código do `git status --porcelain` (lado X ou Y). */
function badge(ch: string): { letter: string; tone: string; name: string } {
  switch (ch) {
    case "A": return { letter: "A", tone: "add", name: "adicionado" };
    case "D": return { letter: "D", tone: "del", name: "excluído" };
    case "R": return { letter: "R", tone: "mod", name: "renomeado" };
    case "C": return { letter: "C", tone: "add", name: "copiado" };
    case "?": return { letter: "U", tone: "new", name: "não rastreado" };
    case "!": return { letter: "!", tone: "del", name: "em conflito" };
    default: return { letter: ch.trim() || "M", tone: "mod", name: "modificado" };
  }
}

const CONFLICT = /^(DD|AU|UD|UA|DU|AA|UU)$/;

export function splitChanges(changes: FileChange[]) {
  const staged: FileChange[] = [];
  const unstaged: FileChange[] = [];
  const conflicts: FileChange[] = [];
  for (const c of changes) {
    const [x, y] = [c.code[0] ?? " ", c.code[1] ?? " "];
    if (CONFLICT.test(c.code)) { conflicts.push(c); continue; }
    if (c.code === "??") { unstaged.push(c); continue; }
    if (x !== " ") staged.push(c);
    if (y !== " ") unstaged.push(c);
  }
  return { staged, unstaged, conflicts };
}

/** Caminhos a enviar ao daemon; tirar uma renomeação do índice exige os dois lados. */
const pathsOf = (cs: FileChange[]) => cs.flatMap((c) => (c.orig_path ? [c.orig_path, c.path] : [c.path]));
const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

export function GitPane({ root }: { root: string }) {
  const api = useApi();
  const { open: openFile } = useOpenFile();
  const st = useAsync(() => api.call<RepoStatus>(M.GIT_STATUS, { root }), [api, root]);
  const log = useAsync(
    // um asafd antigo ainda em execução não manda `parents`/`refs`: sem isto a tela quebraria antes do aviso de versão
    async () => (await api.call<Commit[]>(M.GIT_LOG, { root, limit: 100 })).map((c) => ({ ...c, parents: c.parents ?? [], refs: c.refs ?? [] })),
    [api, root],
  );
  const [message, setMessage] = useStored(`asaf.commitDraft.${root}`);
  const [needMessage, setNeedMessage] = useState(false);
  const [sel, setSel] = useState<Sel>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [ask, setAsk] = useState<Confirmation | null>(null);
  // avança a cada releitura, para o diff aberto acompanhar
  const [tick, setTick] = useState(0);
  const box = useRef<HTMLTextAreaElement>(null);
  const working = useRef(false);

  const refresh = useCallback(() => {
    if (working.current) return;
    void st.reload();
    setTick((t) => t + 1);
  }, [st.reload]);

  useEffect(() => {
    const visible = () => { if (document.visibilityState === "visible") refresh(); };
    const t = setInterval(visible, POLL_MS);
    window.addEventListener("focus", visible);
    const off = api.onNotification((n) => {
      if (n.method === M.EV_THREAD_STATE && n.params.state !== "running") { refresh(); void log.reload(); }
    });
    return () => { clearInterval(t); window.removeEventListener("focus", visible); off(); };
  }, [api, refresh, log.reload]);

  // o histórico só muda quando o status muda (commit, troca de branch, fetch…)
  const key = st.data && JSON.stringify(st.data);
  const lastKey = useRef<string | null>(null);
  useEffect(() => {
    if (lastKey.current && key && key !== lastKey.current) void log.reload();
    lastKey.current = key;
  }, [key, log.reload]);

  /** Executa uma escrita no git por vez; `false` se falhou. */
  async function run(label: string, ...calls: [method: string, params?: object][]): Promise<boolean> {
    if (working.current) return false;
    working.current = true;
    setBusy(label);
    setErr(null);
    let ok = true;
    try {
      for (const [method, params] of calls) st.setData(await api.call<RepoStatus>(method, { root, ...params }));
    } catch (e) {
      ok = false;
      setErr(String(e));
    }
    working.current = false;
    setBusy(null);
    refresh();
    void log.reload();
    return ok;
  }

  const s = st.data;
  const { staged, unstaged, conflicts } = splitChanges(s?.changes ?? []);
  const total = s?.changes.length ?? 0;
  const detached = !s?.branch || s.branch.startsWith("HEAD");
  const branch = !s ? "…" : detached ? "HEAD destacado" : s.branch;
  // como no VS Code: sem nada preparado, o commit leva tudo (e o botão diz isso)
  const all = staged.length === 0;

  const stage = (cs?: FileChange[]) => run("Preparando…", [M.GIT_STAGE, cs && { paths: cs.map((c) => c.path) }]);
  const unstage = (cs?: FileChange[]) => run("Retirando…", [M.GIT_UNSTAGE, cs && { paths: pathsOf(cs) }]);

  function discard(cs: FileChange[]) {
    const fresh = cs.filter((c) => c.code === "??").length;
    const one = cs.length === 1 ? cs[0].path : null;
    const kept = cs.length - fresh;
    const body = one
      ? fresh ? `${one} não está no git e será apagado do disco.` : `${one} volta ao que está ${cs[0].code[0] === " " ? "no último commit" : "preparado"}.`
      : [kept && `${plural(kept, "arquivo perde", "arquivos perdem")} as alterações.`, fresh && `${plural(fresh, "arquivo não rastreado será apagado", "arquivos não rastreados serão apagados")} do disco.`].filter(Boolean).join(" ");
    setAsk({
      title: one && fresh ? "Apagar arquivo" : "Descartar alterações", body: `${body} Não dá para desfazer.`,
      action: one && fresh ? "Apagar" : "Descartar",
      run: () => void run("Descartando…", [M.GIT_DISCARD, { paths: cs.map((c) => c.path) }]),
    });
  }

  async function commit({ amend = false, push = false } = {}) {
    if (busy) return;
    if (conflicts.length) { setErr("Resolva os conflitos e prepare os arquivos antes do commit."); return; }
    if (!message.trim() && !amend) { setNeedMessage(true); box.current?.focus(); return; }
    // no amend sem nada preparado, só a mensagem muda
    const ok = await run(amend ? "Corrigindo o commit…" : "Fazendo commit…", [M.GIT_COMMIT, { message, amend, all: all && !amend }]);
    if (!ok) return;
    setMessage("");
    if (push) await run("Enviando…", [M.GIT_PUSH]);
  }

  const fetch = () => run("Buscando…", [M.GIT_FETCH]);
  const pull = () => run("Puxando…", [M.GIT_PULL]);
  const push = () => run("Enviando…", [M.GIT_PUSH]);
  const sync = () => run("Sincronizando…", ...(s?.behind ? [[M.GIT_PULL] as [string]] : []), ...(s?.ahead ? [[M.GIT_PUSH] as [string]] : []));

  const canCommit = total > 0;
  const primary = canCommit
    ? { label: all ? "Commit de tudo" : "Commit", icon: "check" as IconName, run: () => void commit() }
    : s?.upstream && (s.ahead || s.behind)
      ? { label: `Sincronizar${s.behind ? ` ↓${s.behind}` : ""}${s.ahead ? ` ↑${s.ahead}` : ""}`, icon: "sync" as IconName, run: () => void sync() }
      : s && !s.upstream && !detached && log.data?.length
        ? { label: "Publicar branch", icon: "push" as IconName, run: () => void push() }
        : { label: "Commit", icon: "check" as IconName, run: null };

  const group = (side: Side, title: string, changes: FileChange[], actions: ReactNode) => (
    <Group key={side} id={side} title={title} count={changes.length} actions={actions}>
      <Files
        root={root} side={side} changes={changes} sel={sel} tick={tick} busy={!!busy}
        onSelect={(path) => setSel(sel?.path === path && sel.side === side ? null : { path, side })}
        onOpen={(c) => openFile(root, c.path)}
        onStage={(c) => void stage([c])} onUnstage={(c) => void unstage([c])} onDiscard={(c) => discard([c])}
      />
    </Group>
  );

  return (
    <div className="scm">
      <PaneHeader
        title="Git"
        subtitle={<>
          <Icon name="git-branch" size={12} /><span className="scm-branch">{branch}</span>
          {s?.upstream && (s.ahead > 0 || s.behind > 0) && <span title={`${s.ahead} a enviar, ${s.behind} a receber de ${s.upstream}`}>{[s.behind && `↓${s.behind}`, s.ahead && `↑${s.ahead}`].filter(Boolean).join(" ")}</span>}
        </>}
        actions={<>
          <button type="button" className="pane-btn" onClick={() => { refresh(); void log.reload(); }} aria-label="Atualizar status" title="Atualizar"><Icon name="refresh" size={15} /></button>
          <ActionMenu
            label="Mais ações do git" className="pane-btn"
            actions={[
              [
                { label: "Buscar", icon: "fetch", onSelect: () => void fetch(), disabled: !!busy },
                { label: "Puxar", icon: "pull", onSelect: () => void pull(), disabled: !!busy || !s?.upstream },
                { label: s?.upstream ? "Enviar" : "Publicar branch", icon: "push", onSelect: () => void push(), disabled: !!busy || detached },
              ],
              [
                { label: "Preparar tudo", icon: "plus", onSelect: () => void stage(), disabled: !!busy || !unstaged.length || conflicts.length > 0 },
                { label: "Retirar tudo", icon: "minus", onSelect: () => void unstage(), disabled: !!busy || !staged.length || conflicts.length > 0 },
                { label: "Descartar tudo…", icon: "undo", onSelect: () => discard(unstaged), disabled: !!busy || !unstaged.length, danger: true },
              ],
            ]}
          >
            <Icon name="more" size={16} />
          </ActionMenu>
        </>}
      />

      <Section id="changes" title="Alterações" className="scm-changes">
        <div className="scm-form">
          <textarea
            ref={box} rows={1} value={message} aria-label="Mensagem do commit" aria-invalid={needMessage || undefined}
            aria-describedby={needMessage ? "scm-need-message" : undefined}
            placeholder={"Mensagem (Ctrl+Enter faz o commit)"}
            onChange={(e) => { setMessage(e.target.value); setNeedMessage(false); }}
            onKeyDown={(e) => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && canCommit) { e.preventDefault(); void commit(); } }}
          />
          {needMessage && <p id="scm-need-message" className="scm-need" role="alert">Escreva uma mensagem para o commit.</p>}
          <div className="scm-commit">
            <button type="button" className="scm-primary" onClick={primary.run ?? undefined} disabled={!!busy || !primary.run}>
              {busy ? <span className="spinner" /> : <Icon name={primary.icon} size={15} />}
              <span aria-live="polite">{busy ?? primary.label}</span>
            </button>
            <ActionMenu
              label="Mais opções de commit" className="scm-more" disabled={!!busy || !s}
              actions={[[
                { label: all ? "Commit de tudo" : "Commit", onSelect: () => void commit(), disabled: !canCommit },
                { label: "Commit e enviar", onSelect: () => void commit({ push: true }), disabled: !canCommit || detached },
                { label: "Corrigir último commit (amend)", onSelect: () => void commit({ amend: true }), disabled: !log.data?.length || (!staged.length && !message.trim()) },
              ]]}
            >
              <Icon name="chevron" size={13} className="down" />
            </ActionMenu>
          </div>
        </div>
        {(err ?? st.error) && (
          <div className="error scm-error" role="alert">
            <span>{err ?? st.error}</span>
            {err && <button type="button" className="pane-btn" aria-label="Dispensar erro" onClick={() => setErr(null)}><Icon name="close" size={13} /></button>}
          </div>
        )}

        {conflicts.length > 0 && group("conflict", "Conflitos", conflicts, null)}
        {staged.length > 0 && group("staged", "Alterações preparadas", staged,
          <RowBtn icon="minus" label="Retirar tudo" disabled={!!busy || conflicts.length > 0} onClick={() => void unstage()} />)}
        {unstaged.length > 0 && group("unstaged", "Alterações", unstaged, <>
          <RowBtn icon="undo" label="Descartar tudo" disabled={!!busy} onClick={() => discard(unstaged)} />
          <RowBtn icon="plus" label="Preparar tudo" disabled={!!busy || conflicts.length > 0} onClick={() => void stage()} />
        </>)}
        {s && total === 0 && <p className="pane-empty">Nenhuma alteração para commit.</p>}
        {!s && !st.error && <p className="pane-empty">Lendo o repositório…</p>}
      </Section>

      <Section
        id="graph" title="Gráfico" className="scm-graph"
        actions={<>
          <RowBtn icon="fetch" label="Buscar do remoto" disabled={!!busy} onClick={() => void fetch()} />
          <RowBtn icon="pull" label="Puxar" disabled={!!busy || !s?.upstream} onClick={() => void pull()} />
          <RowBtn icon="push" label={s && !s.upstream ? "Publicar branch" : "Enviar"} disabled={!!busy || detached} onClick={() => void push()} />
        </>}
      >
        {log.error && <div className="error" role="alert">{log.error}</div>}
        {log.data?.length === 0 && <p className="pane-empty">Nenhum commit ainda.</p>}
        {!!log.data?.length && <GitGraph commits={log.data} />}
      </Section>

      {ask && <ConfirmDialog ask={ask} onClose={() => setAsk(null)} />}
    </div>
  );
}

function useCollapsed(id: string): [boolean, () => void] {
  const [v, set] = useStored(`asaf.git.${id}`, "open");
  return [v !== "open", () => set(v === "open" ? "closed" : "open")];
}

/** Seção do painel, com rolagem própria. */
function Section({ id, title, className, actions, children }: { id: string; title: string; className: string; actions?: ReactNode; children: ReactNode }) {
  const [collapsed, toggle] = useCollapsed(id);
  const body = useId();
  return (
    <section className={`scm-section ${className} ${collapsed ? "collapsed" : ""}`} aria-label={title}>
      <div className="scm-head">
        <h4><button type="button" className="scm-toggle" aria-expanded={!collapsed} aria-controls={body} onClick={toggle}><Icon name="chevron" size={13} className={collapsed ? "" : "down"} />{title}</button></h4>
        {actions && !collapsed && <span className="scm-tools">{actions}</span>}
      </div>
      <div id={body} className="scm-body" hidden={collapsed}>{!collapsed && children}</div>
    </section>
  );
}

function Group({ id, title, count, actions, children }: { id: string; title: string; count: number; actions: ReactNode; children: ReactNode }) {
  const [collapsed, toggle] = useCollapsed(`group.${id}`);
  return (
    <div className="scm-group" role="group" aria-label={title}>
      <div className="scm-row group">
        <button type="button" className="scm-main" aria-expanded={!collapsed} onClick={toggle}>
          <Icon name="chevron" size={13} className={collapsed ? "" : "down"} /><span className="scm-name">{title}</span>
        </button>
        <span className="scm-actions">{actions}</span>
        <span className="scm-count">{count}</span>
      </div>
      {!collapsed && children}
    </div>
  );
}

function RowBtn({ icon, label, name, disabled, onClick }: { icon: IconName; label: string; /** nome acessível, se precisar de mais contexto */ name?: string; disabled?: boolean; onClick: () => void }) {
  return <button type="button" className="scm-btn" aria-label={name ?? label} title={label} disabled={disabled} onClick={onClick}><Icon name={icon} size={14} /></button>;
}

function Files({ root, side, changes, sel, tick, busy, onSelect, onOpen, onStage, onUnstage, onDiscard }: {
  root: string; side: Side; changes: FileChange[]; sel: Sel; tick: number; busy: boolean;
  onSelect: (path: string) => void; onOpen: (c: FileChange) => void;
  onStage: (c: FileChange) => void; onUnstage: (c: FileChange) => void; onDiscard: (c: FileChange) => void;
}) {
  const [limit, setLimit] = useState(PAGE);
  return (
    <ul>
      {changes.slice(0, limit).map((c) => {
        const ch = side === "conflict" ? "!" : c.code === "??" ? "?" : c.code[side === "staged" ? 0 : 1];
        const b = badge(ch);
        const slash = c.path.lastIndexOf("/");
        const name = c.path.slice(slash + 1);
        const active = sel?.path === c.path && sel.side === side;
        return (
          <li key={c.path}>
            <div className={`scm-row entry ${active ? "active" : ""} ${ch === "D" ? "deleted" : ""}`}>
              <button type="button" className="scm-main" aria-expanded={active} title={c.orig_path ? `${c.orig_path} → ${c.path}` : c.path} onClick={() => onSelect(c.path)}>
                <FileTypeIcon name={name} />
                <span className="scm-name">{name}</span>
                {slash > 0 && <span className="scm-dir">{c.path.slice(0, slash)}</span>}
                <span className="sr-only">, {b.name}</span>
              </button>
              <span className="scm-actions">
                {ch !== "D" && <RowBtn icon="open-file" label="Abrir arquivo" name={`Abrir ${c.path}`} onClick={() => onOpen(c)} />}
                {side === "unstaged" && <RowBtn icon="undo" label={ch === "?" ? "Apagar arquivo" : "Descartar alterações"} name={`${ch === "?" ? "Apagar" : "Descartar alterações em"} ${c.path}`} disabled={busy} onClick={() => onDiscard(c)} />}
                {side === "staged"
                  ? <RowBtn icon="minus" label="Retirar" name={`Retirar ${c.path}`} disabled={busy} onClick={() => onUnstage(c)} />
                  : <RowBtn icon="plus" label={side === "conflict" ? "Marcar como resolvido" : "Preparar"} name={`${side === "conflict" ? "Marcar como resolvido" : "Preparar"} ${c.path}`} disabled={busy} onClick={() => onStage(c)} />}
              </span>
              <span className={`status-letter ${b.tone}`} aria-hidden title={b.name}>{b.letter}</span>
            </div>
            {active && <Diff root={root} path={c.path} staged={side === "staged"} untracked={ch === "?"} tick={tick} />}
          </li>
        );
      })}
      {changes.length > limit && <li><button type="button" className="ghost scm-show-more" onClick={() => setLimit(limit + PAGE)}>Mostrar mais ({changes.length - limit})</button></li>}
    </ul>
  );
}

function Diff({ root, path, staged, untracked, tick }: { root: string; path: string; staged: boolean; untracked: boolean; tick: number }) {
  const api = useApi();
  const diff = useAsync(() => (untracked ? Promise.resolve("") : api.call<string>(M.GIT_DIFF, { root, file: path, staged })), [api, root, path, staged, untracked]);
  const first = useRef(true);
  useEffect(() => {
    if (first.current) { first.current = false; return; }
    void diff.reload();
  }, [tick, diff.reload]);
  if (diff.error) return <div className="error" role="alert">{diff.error}</div>;
  if (!diff.data) {
    return <p className="pane-empty scm-nodiff">{diff.data === null ? "Carregando…" : untracked ? "Arquivo novo: ainda não há versão anterior para comparar." : "Sem diferenças de texto (arquivo binário ou só permissões)."}</p>;
  }
  return (
    <pre className="diff scm-diff" tabIndex={0} aria-label={`Diferenças em ${path}`}>
      {hunks(diff.data).map((l, i) => (
        <div key={i} className={l.startsWith("+") ? "add" : l.startsWith("-") ? "del" : l.startsWith("@@") ? "hunk" : ""}>{l || " "}</div>
      ))}
    </pre>
  );
}

/** Só os trechos: o cabeçalho (`diff --git`, `index`…) repete o que a linha já diz. */
function hunks(raw: string): string[] {
  const lines = raw.replace(/\n$/, "").split("\n");
  const i = lines.findIndex((l) => l.startsWith("@@"));
  return i > 0 ? lines.slice(i) : lines;
}
