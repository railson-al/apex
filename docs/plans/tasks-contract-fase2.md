# Contrato — Fase 2: Orquestrador, fila, worktrees, Pesquisa → Planejamento → Aprovação

Complementa `tasks-contract.md` (Fase 1). `PROTOCOL_VERSION` 6 → **7**.

## 1. Configuração de pipeline

`Settings` ganha `pipeline` com `#[serde(default)]` (settings antigos continuam válidos):

```ts
interface StageConfig {            // todos opcionais: ausente = herda o próximo nível
  agent?: AgentKind | null;
  model?: string | null;
  effort?: Effort | null;
  permission_mode?: PermissionMode | null;
}
type PipelineStage = "research" | "planning" | "implementing" | "review";
interface PipelineSettings {
  max_concurrent: number;          // padrão 2, mínimo 1
  max_review_attempts: number;     // padrão 3 (usado na Fase 3)
  stages: Partial<Record<PipelineStage, StageConfig>>;
}
interface Settings { default_agent; theme; worktree_root; pipeline: PipelineSettings }
```

`projects` ganha coluna `pipeline_config TEXT` (JSON `Partial<Record<PipelineStage, StageConfig>>`), exposta em `Project.pipeline_config` e editável por `project.update_meta` (ou o método equivalente existente para `ProjectMeta`). `Task.agent_config` usa o mesmo formato.

**Resolução** (função pura `resolve_stage(stage, task, project, settings) -> ResolvedStage`), campo a campo: Task > Projeto > Global > padrões:
- `agent`: … > `project.default_agent` > `settings.default_agent`
- `permission_mode` padrão: `plan` para research/planning/review; `auto` para implementing
- `model`/`effort`: ausente = padrão da CLI

## 2. Estados e transições

| De | Gatilho | Para (stage / status) |
|---|---|---|
| backlog | usuário move para To Do | todo / queued |
| todo/queued | scheduler pega (há vaga) | prepara worktree → research / running |
| research/running | agente termina ok | planning / running (mesma vaga) |
| planning/running | agente termina ok | awaiting_approval / waiting_human (libera vaga) |
| awaiting_approval | `task.approve` | implementing / queued |
| awaiting_approval | `task.request_changes` | planning / queued (gera plano vN+1 com o feedback) |
| qualquer ativo | `task.cancel` | canceled / idle (cancela thread em execução; worktree preservada) |
| qualquer/running | falha do agente ou do git | mesma stage / error (`error` preenchido; worktree preservada) |
| error / blocked | `task.retry` | mesma stage / queued |
| daemon reinicia | task com status running | mesma stage / queued |

- Na Fase 2, tasks em `implementing`/`queued` **ficam aguardando** (sem handler ainda); a Fase 3 liga essa etapa.
- `waiting_human`, `blocked`, `error`, `idle` não ocupam vaga.
- **Movimentação manual** (`task.move`) só é permitida para `backlog`, `todo`, `done`, `canceled`, e reordenação dentro da mesma raia. Mover para `backlog` uma task em execução cancela a execução. Outras raias → erro `INVALID_PARAMS` "etapa controlada pela pipeline".

## 3. Fila / scheduler

- Elegíveis: `status = queued` e stage com handler (`todo`, `research`, `planning` na Fase 2).
- Ordem: prioridade (`urgent > high > medium > low`), depois `queue_pos`, depois `created_at`.
- Vagas: `max_concurrent` lido a cada ciclo (alterar vale na hora; reduzir não interrompe as em curso).
- Um task_id nunca roda em dois workers (conjunto `active` em memória sob mutex + status persistido).
- O scheduler acorda por `Notify` (create/move/approve/request_changes/retry/settings.set/fim de etapa) e por tick de 15 s.

## 4. Worktree da task

Ao sair de `todo`:
1. `git fetch origin <base>` (best-effort: ignora se não houver remote).
2. Valida base: existe `origin/<base>` ou `<base>` local; senão → error "branch base não encontrada".
3. Branch `apex/task-<number>-<slug(title, 40)>`; se já existir, reaproveita.
4. Worktree em `<worktree_root resolvido>/<nome do projeto>/task-<number>` (via `apex_git::add_worktree`, base `origin/<base>` se existir).
5. Copia anexos para `<worktree>/.apex/attachments/` e garante `.apex/` no `info/exclude` do repo.
6. Grava `branch` e `worktree_path` na task; evento `worktree_created`.

## 5. Execução de etapa

- Cada etapa cria uma **thread** vinculada: `threads` ganha colunas `task_id TEXT NULL` e `stage TEXT NULL`; título `"#<n> <Etapa>"`. Prompt enviado com `RunOptions` resolvidas.
- `thread.list` **exclui** threads com `task_id` (ficam só no detalhe da task).
- O daemon precisa aguardar o fim do turno: `start_turn` passa a devolver também um `oneshot::Receiver<TurnOutcome { failed: bool, text: String }>` (`text` = todo o texto do assistente do turno), sem mudar o comportamento atual de `thread.send`.
- Prompts (pt-BR) em `apexd/src/pipeline/prompts.rs`:
  - **Pesquisa**: demanda (título, descrição, anexos com caminhos relativos), projeto e branch; pede análise do código, arquivos/módulos impactados, padrões reaproveitáveis, dependências, riscos; **não alterar arquivos**; resposta final em markdown.
  - **Planejamento**: demanda + resultado da pesquisa (+ plano anterior e feedback do usuário, se houver); pede plano proporcional à complexidade com: entendimento, solução, etapas, arquivos impactados, riscos/dependências, critérios de aceite, validações/testes; **não alterar arquivos**.
- Resultado de cada etapa = texto final do assistente → `task_artifacts`.

```sql
CREATE TABLE IF NOT EXISTS task_artifacts (
  id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  stage TEXT NOT NULL, kind TEXT NOT NULL, version INTEGER NOT NULL,
  content TEXT NOT NULL, thread_id TEXT, created_at INTEGER NOT NULL
);
```
`kind ∈ research | plan | feedback`; `version` incrementa por (task, kind).

## 6. RPC novo / alterado

```ts
interface TaskArtifact { id; task_id; stage: TaskStage; kind: string; version: number; content: string; thread_id: string | null; created_at: number }
interface TaskThreadRef { id: string; stage: TaskStage; state: ThreadState; agent: AgentKind; created_at: number }
```

| Método | Params | Resultado |
|---|---|---|
| `task.get` (alterado) | `{ id }` | `{ task, events, artifacts: TaskArtifact[], threads: TaskThreadRef[] }` |
| `task.approve` | `{ id }` | `Task` (exige `awaiting_approval`) |
| `task.request_changes` | `{ id, feedback }` | `Task` (exige `awaiting_approval`, feedback não vazio; grava artifact `feedback`) |
| `task.cancel` | `{ id }` | `Task` |
| `task.retry` | `{ id }` | `Task` (exige status `error` ou `blocked`) |
| `pipeline.status` | `{}` | `{ max_concurrent, running: number, queued: number, active: string[] }` |

Eventos: `task.updated` em toda transição; `pipeline.status` (payload = resultado de `pipeline.status`) quando vagas mudam. Eventos de etapa (`stage_started`, `stage_finished`, `stage_failed`, `approved`, `changes_requested`, `canceled`, `worktree_created`) vão para `task_events`.

## 7. Testes obrigatórios (daemon)

Com `spec_hook` (CLI trocada por `cat fixture`):
- task em To Do → research → planning → awaiting_approval, com artifacts research v1 e plan v1, worktree e branch criadas.
- `request_changes` → plan v2 e volta para awaiting_approval.
- `approve` → implementing/queued.
- `max_concurrent = 1` com 2 tasks: a segunda só começa quando a primeira libera a vaga.
- falha do agente → status error; `retry` → recomeça a etapa.
- reinício: task `running` vira `queued`.
- resolução de config Task > Projeto > Global (teste unitário puro).
- `task.move` para raia controlada é rejeitado.
