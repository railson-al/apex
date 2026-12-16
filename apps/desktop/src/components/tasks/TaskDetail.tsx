import { useEffect, useState } from "react";
import { Markdown } from "../threads/Markdown";
import { useApi } from "../../lib/api";
import { confirmAction } from "../../lib/confirm";
import {
  M,
  type Project,
  type ReviewResult,
  type Task,
  type TaskArtifact,
  type TaskDetailResult,
  type TaskThreadRef,
  type ThreadState,
} from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";
import { Icon } from "../common/Icon";
import { AGENT_META } from "../common/AgentIcon";
import { ThreadLog } from "../threads/ThreadLog";
import { PRIORITY_OPTIONS, STATUS_LABEL, baseName, formatBytes, isActiveStage, laneTitle } from "../../lib/tasks";
import { pickFiles } from "../../lib/pickFiles";
import type { TasksState } from "../../lib/useTasks";
import { BranchPicker } from "./BranchPicker";
import { TaskPrActions } from "./TaskPrActions";
import { TaskPipelineConfig } from "./PipelineOverrides";
import { TaskConsumption } from "./TaskMetrics";

export type TaskActions = Pick<
  TasksState,
  "update" | "remove" | "attach" | "detach" | "approve" | "requestChanges" | "cancel" | "retry"
>;

type TabId = "details" | "research" | "plan" | "results" | "runs" | "timeline";
const TABS: { id: TabId; label: string }[] = [
  { id: "details", label: "Detalhes" },
  { id: "research", label: "Pesquisa" },
  { id: "plan", label: "Plano" },
  { id: "results", label: "Resultados" },
  { id: "runs", label: "Execuções" },
  { id: "timeline", label: "Timeline" },
];

const THREAD_STATE_LABEL: Record<ThreadState, string> = { idle: "Concluída", running: "Executando", error: "Erro" };

const timeFmt = (ms: number) =>
  new Date(ms).toLocaleString("pt-BR", { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" });

/**
 * Painel lateral de uma task. Abas: Detalhes (edição, pipeline, anexos), Pesquisa,
 * Plano (versões + feedbacks), Execuções (log somente leitura) e Timeline.
 * Com a task aguardando aprovação, a barra de ações fica fixa no topo.
 * Use `key={task.id}` ao montar para que os rascunhos sejam recriados ao trocar de task.
 */
export function TaskDetail({ task, project, actions, onClose }: {
  task: Task; project: Project | null; actions: TaskActions; onClose: () => void;
}) {
  const api = useApi();
  // recarrega ao receber task.updated (o `task` muda) e ao mudar de etapa/status
  const detail = useAsync(
    () => api.call<TaskDetailResult>(M.TASK_GET, { id: task.id }),
    [api, task.id, task.updated_at, task.stage, task.status],
  );
  // A thread nasce depois da transição da task para running. O evento da
  // thread permite descobri-la sem esperar a etapa terminar para abrir o log.
  useEffect(() => api.onNotification((n) => {
    if (task.status === "running" && n.method === M.EV_THREAD_STATE) void detail.reload();
  }), [api, task.status, detail.reload]);
  // mantém o último resultado enquanto recarrega: evita as abas piscarem
  const [snap, setSnap] = useState<TaskDetailResult | null>(null);
  useEffect(() => { if (detail.data) setSnap(detail.data); }, [detail.data]);
  const d = detail.data ?? snap;

  const awaiting = task.stage === "awaiting_approval";
  const active = isActiveStage(task.stage);
  const failed = task.status === "error" || task.status === "blocked";
  const blockedReview = task.stage === "review" && task.status === "blocked";

  const [tab, setTab] = useState<TabId>(awaiting ? "plan" : blockedReview ? "results" : "details");
  const [requesting, setRequesting] = useState(false);
  const [feedback, setFeedback] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  // rascunhos da aba Detalhes
  const [title, setTitle] = useState(task.title);
  const [description, setDescription] = useState(task.description);
  const [priority, setPriority] = useState(task.priority);
  const [baseBranch, setBaseBranch] = useState(task.base_branch);
  const [saving, setSaving] = useState(false);

  const dirty =
    title.trim() !== task.title ||
    description !== task.description ||
    priority !== task.priority ||
    baseBranch.trim() !== task.base_branch;
  const canSave = dirty && !saving && !!title.trim() && !!baseBranch.trim();

  function reset() {
    setTitle(task.title);
    setDescription(task.description);
    setPriority(task.priority);
    setBaseBranch(task.base_branch);
    setError(null);
  }

  async function save() {
    setSaving(true);
    setError(null);
    try {
      await actions.update(task.id, {
        title: title.trim(),
        description,
        priority,
        base_branch: baseBranch.trim(),
      });
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  }

  /** Executa uma ação de pipeline: uma por vez, com o erro exibido no painel. */
  async function act(kind: string, fn: () => Promise<unknown>, after?: () => void) {
    setBusy(kind);
    setError(null);
    try {
      await fn();
      after?.();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  async function cancel() {
    if (!(await confirmAction({ title: "Cancelar task?", body: `#${task.number} "${task.title}". A worktree é preservada.`, action: "Cancelar task" }))) return;
    void act("cancel", () => actions.cancel(task.id));
  }

  function sendFeedback() {
    const text = feedback.trim();
    if (!text) return;
    void act("changes", () => actions.requestChanges(task.id, text), () => {
      setFeedback("");
      setRequesting(false);
    });
  }

  async function addFiles() {
    setError(null);
    try {
      const picked = await pickFiles();
      const errors: string[] = [];
      for (const p of picked) {
        try {
          await actions.attach(task.id, p);
        } catch (e) {
          errors.push(`${baseName(p)} (${String(e)})`);
        }
      }
      if (errors.length) setError(`Não foi possível anexar: ${errors.join("; ")}`);
    } catch (e) {
      setError(String(e));
    }
  }

  async function removeAttachment(attId: string) {
    setError(null);
    try {
      await actions.detach(task.id, attId);
    } catch (e) {
      setError(String(e));
    }
  }

  async function removeTask() {
    if (!(await confirmAction({ title: "Excluir task?", body: `#${task.number} "${task.title}". Os anexos também serão apagados.`, action: "Excluir" }))) return;
    try {
      await actions.remove(task.id);
      onClose();
    } catch (e) {
      setError(String(e));
    }
  }

  const artifacts = d?.artifacts ?? [];
  const threads = d?.threads ?? [];

  return (
    <aside className="task-drawer" aria-label={`Detalhes da task ${task.number}`}>
      <header className="task-drawer-head">
        <div className="task-drawer-ident">
          <span className="kanban-card-number">#{task.number}</span>
          <span className="task-drawer-meta">
            {project?.name ?? "Projeto removido"} · {laneTitle(task.stage)} · {STATUS_LABEL[task.status]}
          </span>
        </div>
        <button type="button" className="ghost icon-btn" aria-label="Fechar detalhes" title="Fechar" onClick={onClose}>
          <Icon name="close" size={16} />
        </button>
      </header>

      {(task.stage === "pull_request" || task.pr_url) && <TaskPrActions task={task} />}

      {(awaiting || active) && (
        <div className="task-actionbar" role="toolbar" aria-label="Ações da task">
          {awaiting && (
            <>
              <button type="button" onClick={() => void act("approve", () => actions.approve(task.id), () => setRequesting(false))} disabled={!!busy}>
                {busy === "approve" ? "Aprovando…" : "Aprovar plano"}
              </button>
              <button
                type="button" className="frosted" aria-expanded={requesting}
                onClick={() => setRequesting((v) => !v)} disabled={!!busy}
              >
                Solicitar alterações
              </button>
            </>
          )}
          <button type="button" className="task-cancel" onClick={cancel} disabled={!!busy}>
            {awaiting ? "Cancelar task" : "Cancelar"}
          </button>
        </div>
      )}

      {awaiting && requesting && (
        <div className="task-feedback">
          <label>Feedback para o planejamento
            <textarea
              aria-label="Feedback para o planejamento"
              rows={4}
              placeholder="O que deve mudar no plano? Obrigatório."
              value={feedback}
              onChange={(e) => setFeedback(e.target.value)}
              disabled={!!busy}
            />
          </label>
          <div className="row end">
            <button type="button" className="ghost" onClick={() => setRequesting(false)} disabled={!!busy}>Voltar</button>
            <button type="button" onClick={sendFeedback} disabled={!feedback.trim() || !!busy}>
              {busy === "changes" ? "Enviando…" : "Enviar feedback"}
            </button>
          </div>
        </div>
      )}

      {failed && (
        <div className="task-failed" role="alert">
          <Icon name="alert" size={14} />
          <span className="task-failed-text">
            {task.error ?? (task.status === "blocked" ? "Task bloqueada." : "A etapa falhou.")}
            {blockedReview && <span className="small"> Retomar implementação reinicia o contador de reviews e mantém o feedback anterior.</span>}
          </span>
          <button type="button" className="frosted small-btn" onClick={() => void act("retry", () => actions.retry(task.id))} disabled={!!busy}>
            {busy === "retry" ? "Tentando…" : blockedReview ? "Retomar implementação" : "Tentar novamente"}
          </button>
        </div>
      )}

      {error && <div className="error task-drawer-error">{error}</div>}

      <nav className="task-tabs" role="tablist" aria-label="Seções da task">
        {TABS.map((t) => (
          <button
            key={t.id}
            type="button"
            role="tab"
            id={`task-tab-${t.id}`}
            aria-selected={tab === t.id}
            aria-controls={`task-panel-${t.id}`}
            className={tab === t.id ? "task-tab is-active" : "task-tab"}
            onClick={() => setTab(t.id)}
          >
            {t.label}
          </button>
        ))}
      </nav>

      <div className="task-drawer-body" role="tabpanel" id={`task-panel-${tab}`} aria-labelledby={`task-tab-${tab}`}>
        {tab === "details" && (
          <>
            <section className="task-section">
              <label className="task-title-field"><span>Título</span>
                <input aria-label="Título da task" placeholder="Sem título" value={title} onChange={(e) => setTitle(e.target.value)} disabled={saving} />
              </label>
              <div className="task-props">
                <label>Prioridade
                  <select aria-label="Prioridade da task" value={priority} onChange={(e) => setPriority(e.target.value as Task["priority"])} disabled={saving}>
                    {PRIORITY_OPTIONS.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
                  </select>
                </label>
                <label>Branch base
                  <BranchPicker id="task-detail-base-branch" root={project?.path ?? null} value={baseBranch} onChange={setBaseBranch} />
                </label>
              </div>
              <label className="task-desc-field"><span>Descrição</span>
                <textarea
                  aria-label="Descrição da task" placeholder="Adicione uma descrição em Markdown…" value={description}
                  onChange={(e) => setDescription(e.target.value)} disabled={saving}
                />
              </label>
              {dirty && (
                <div className="row end">
                  <button type="button" className="ghost" onClick={reset} disabled={saving}>Desfazer</button>
                  <button type="button" onClick={() => void save()} disabled={!canSave}>
                    {saving ? "Salvando…" : "Salvar alterações"}
                  </button>
                </div>
              )}
            </section>

            <TaskPipelineConfig task={task} actions={actions} />
            <TaskConsumption task={task} stages={d?.usage_by_stage} />

            {(task.branch || task.worktree_path || task.pr_number !== null || task.pr_url) && (
              <section className="task-section">
                <h4 className="task-section-title">Pipeline</h4>
                <dl className="task-dl">
                  {task.branch && (<><dt>Branch</dt><dd><code>{task.branch}</code></dd></>)}
                  {task.worktree_path && (<><dt>Worktree</dt><dd><code>{task.worktree_path}</code></dd></>)}
                  {task.pr_number !== null && (
                    <>
                      <dt>Pull request</dt>
                      <dd>
                        #{task.pr_number}{task.pr_state ? ` · ${task.pr_state}` : ""}
                      </dd>
                    </>
                  )}
                </dl>
              </section>
            )}

            <section className="task-section">
              <div className="task-files-head">
                <h4 className="task-section-title">Anexos</h4>
                <button type="button" className="frosted small-btn" onClick={() => void addFiles()}>
                  <Icon name="paperclip" size={14} /> Adicionar anexos
                </button>
              </div>
              {task.attachments.length === 0 ? (
                <p className="muted small">Nenhum anexo.</p>
              ) : (
                <ul className="task-files">
                  {task.attachments.map((a) => (
                    <li key={a.id} title={a.path}>
                      <span className="task-file-name">{a.name}</span>
                      <span className="muted small">{formatBytes(a.size)}</span>
                      <button
                        type="button"
                        className="ghost icon-btn"
                        aria-label={`Remover anexo ${a.name}`}
                        onClick={() => void removeAttachment(a.id)}
                      >
                        <Icon name="trash" size={13} />
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </section>

            <section className="task-section task-danger">
              <button type="button" className="danger" onClick={() => void removeTask()}>
                <Icon name="trash" size={14} /> Excluir task
              </button>
            </section>
          </>
        )}

        {tab === "research" && <ResearchPanel artifacts={artifacts} loading={detail.loading && !d} error={detail.error} running={task.stage === "research"} />}

        {tab === "plan" && <PlanPanel artifacts={artifacts} loading={detail.loading && !d} error={detail.error} running={task.stage === "planning"} />}

        {tab === "results" && <ResultsPanel artifacts={artifacts} attempts={task.review_attempts} loading={detail.loading && !d} error={detail.error} />}

        {tab === "runs" && <RunsPanel threads={threads} loading={detail.loading && !d} />}

        {tab === "timeline" && (
          <section className="task-section">
            {detail.error && !d && <div className="error small">{detail.error}</div>}
            {!d && detail.loading && <p className="muted small">Carregando…</p>}
            {d && d.events.length === 0 && <p className="muted small">Sem eventos.</p>}
            {d && d.events.length > 0 && (
              <ol className="task-timeline">
                {d.events.map((ev) => (
                  <li key={ev.id}>
                    <time dateTime={new Date(ev.created_at).toISOString()}>{timeFmt(ev.created_at)}</time>
                    <span className="task-event-kind">{ev.kind}</span>
                    <span>{ev.message}</span>
                  </li>
                ))}
              </ol>
            )}
          </section>
        )}
      </div>
    </aside>
  );
}

function ResearchPanel({ artifacts, loading, error, running }: {
  artifacts: TaskArtifact[]; loading: boolean; error: string | null; running: boolean;
}) {
  const latest = latestOf(artifacts, "research");
  if (error && !latest) return <div className="error small">{error}</div>;
  if (loading && !latest) return <p className="muted small">Carregando…</p>;
  if (!latest) return <p className="muted small">{running ? "Pesquisa em andamento…" : "A pesquisa ainda não foi feita."}</p>;
  return (
    <section className="task-section">
      <p className="muted small task-artifact-meta">Versão {latest.version} · {timeFmt(latest.created_at)}</p>
      <div className="msg assistant task-markdown"><Markdown>{latest.content}</Markdown></div>
    </section>
  );
}

function PlanPanel({ artifacts, loading, error, running }: {
  artifacts: TaskArtifact[]; loading: boolean; error: string | null; running: boolean;
}) {
  const plans = artifacts.filter((a) => a.kind === "plan").sort((a, b) => a.version - b.version);
  const feedbacks = artifacts.filter((a) => a.kind === "feedback").sort((a, b) => a.created_at - b.created_at);
  const [picked, setPicked] = useState<number | null>(null);
  if (error && !plans.length) return <div className="error small">{error}</div>;
  if (loading && !plans.length) return <p className="muted small">Carregando…</p>;
  if (!plans.length) return <p className="muted small">{running ? "Plano em andamento…" : "Nenhum plano ainda."}</p>;

  const current = plans.find((p) => p.version === picked) ?? plans[plans.length - 1];
  const idx = plans.indexOf(current);
  const prev = plans[idx - 1];
  // feedbacks que levaram a esta versão: entre a versão anterior e esta
  const why = feedbacks.filter((f) => (!prev || f.created_at > prev.created_at) && f.created_at <= current.created_at);

  return (
    <section className="task-section">
      <div className="task-files-head">
        <label className="task-version">Versão
          <select aria-label="Versão do plano" value={current.version} onChange={(e) => setPicked(Number(e.target.value))}>
            {plans.map((p) => <option key={p.id} value={p.version}>v{p.version}</option>)}
          </select>
        </label>
        <span className="muted small">{timeFmt(current.created_at)}</span>
      </div>
      {why.length > 0 && (
        <details className="task-feedbacks" open>
          <summary>Feedback que gerou a v{current.version} ({why.length})</summary>
          {why.map((f) => (
            <div key={f.id} className="task-feedback-item">
              <span className="muted small">{timeFmt(f.created_at)}</span>
              <p>{f.content}</p>
            </div>
          ))}
        </details>
      )}
      <div className="msg assistant task-markdown"><Markdown>{current.content}</Markdown></div>
    </section>
  );
}

function ResultsPanel({ artifacts, attempts, loading, error }: {
  artifacts: TaskArtifact[]; attempts: number; loading: boolean; error: string | null;
}) {
  const results = artifacts.filter((a) => ["implementation", "review", "pr_feedback", "pr_body"].includes(a.kind));
  return (
    <section className="task-section task-results">
      <p className="muted small">Reviews realizados: {attempts}</p>
      {error && <div className="error small">{error}</div>}
      {loading && !results.length && <p className="muted small">Carregando…</p>}
      {!loading && !results.length && <p className="muted small">Nenhum resultado de implementação ou review ainda.</p>}
      {results.map((a) => {
        let review: ReviewResult | null = null;
        let markdown = a.content;
        if (a.kind === "review") {
          const match = a.content.match(/<apex-result>([\s\S]*?)<\/apex-result>\s*$/);
          if (match) {
            try {
              const parsed = JSON.parse(match[1]) as ReviewResult;
              if (["approved", "changes_requested"].includes(parsed.verdict) &&
                  typeof parsed.summary === "string" && Array.isArray(parsed.findings) &&
                  parsed.findings.every((f) => typeof f === "string")) {
                review = parsed;
                markdown = a.content.slice(0, match.index).trim();
              }
            } catch { /* Histórico antigo/inválido continua acessível em texto. */ }
          }
        }
        return (
          <article key={a.id} className="task-result">
            <h4>{({ review:"Review", implementation:"Implementação", pr_feedback:"Feedback do PR", pr_body:"Descrição do PR" } as Record<string,string>)[a.kind]} v{a.version}</h4>
            <p className="muted small">{timeFmt(a.created_at)}</p>
            {review && <>
              <strong>{review.verdict === "approved" ? "Aprovado" : "Alterações solicitadas"}</strong>
              <p>{review.summary}</p>
              {review.findings.length > 0 && <ul>{review.findings.map((f, i) => <li key={i}>{f}</li>)}</ul>}
            </>}
            {markdown && <div className="msg assistant task-markdown"><Markdown>{markdown}</Markdown></div>}
          </article>
        );
      })}
    </section>
  );
}

function RunsPanel({ threads, loading }: { threads: TaskThreadRef[]; loading: boolean }) {
  const [openId, setOpenId] = useState<string | null>(null);
  const ordered = [...threads].sort((a, b) => a.created_at - b.created_at);
  if (loading && !threads.length) return <p className="muted small">Carregando…</p>;
  if (!ordered.length) return <p className="muted small">Nenhuma execução ainda.</p>;
  const open = ordered.find((t) => t.id === openId) ?? null;
  return (
    <section className="task-section">
      <ul className="task-runs">
        {ordered.map((t) => (
          <li key={t.id}>
            <button
              type="button"
              className={t.id === openId ? "task-run is-open" : "task-run"}
              aria-pressed={t.id === openId}
              onClick={() => setOpenId(t.id === openId ? null : t.id)}
            >
              <span className="task-run-stage">{laneTitle(t.stage)}</span>
              <span className="task-run-agent">{AGENT_META[t.agent].name}</span>
              <span className={`task-run-state is-${t.state}`}>{THREAD_STATE_LABEL[t.state]}</span>
              <time className="muted small" dateTime={new Date(t.created_at).toISOString()}>{timeFmt(t.created_at)}</time>
            </button>
          </li>
        ))}
      </ul>
      {open && (
        <div className="task-log-box" aria-label={`Log de ${laneTitle(open.stage)}`}>
          <ThreadLog
            key={open.id}
            threadId={open.id}
            agent={open.agent}
            running={open.state === "running"}
            className="task-log"
            empty={<p className="muted small">Sem mensagens.</p>}
          />
        </div>
      )}
    </section>
  );
}

function latestOf(artifacts: TaskArtifact[], kind: string): TaskArtifact | undefined {
  return artifacts.filter((a) => a.kind === kind).sort((a, b) => b.version - a.version)[0];
}
