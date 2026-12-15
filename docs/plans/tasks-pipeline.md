# Plano — Tasks & Pipeline Autônoma de Desenvolvimento

Status: Fases 1 a 5 implementadas e validadas. Validações em `tasks-fase2-validacao.md`, `tasks-fase3-validacao.md`, `tasks-fase4-validacao.md` e `tasks-fase5-validacao.md`. Data: 2026-12-05.

## Diagnóstico inicial da arquitetura (antes da implementação)

- **Daemon `apexd`** (JSON-RPC NDJSON sobre Unix socket) + **SQLite** em `apex-core` (`projects`, `threads`, `messages`, `usage`, `settings`). Migrações por `CREATE TABLE IF NOT EXISTS` + `ALTER ... ADD COLUMN` tolerante.
- **Agentes** (`apex-agents`): trait `AgentAdapter` comum para Claude, Codex, Gemini e OpenCode, todos headless via CLI, com `RunOptions` (modelo, effort, modo de permissão). `runner::spawn` sempre emite `Done` no fim → já é a "interface padronizada" que a spec pede.
- **Threads**: conversa de um agente numa worktree; `start_turn` (`apexd/src/handlers.rs`) persiste mensagens e emite `thread.event`/`thread.state`. Sem fila, sem limite global, sem lock por worktree.
- **Git** (`apex-git`): worktree add/remove, status, diff, log, `gh pr list`. **Não existe** fetch, commit, push, `gh pr create` nem `gh pr view`.
- **Frontend**: `Api.call(method, params)` genérico (nada a mudar no Tauri), `mockApi` para testes, `ChatPanel` reaproveitável (em modo leitura) para mostrar a execução de cada etapa.
- **Tasks hoje**: Kanban só em `localStorage` (`apex.tasks`), sem vínculo com projeto/daemon.
- RPC tem timeout de 60 s → tudo que é longo responde na hora e reporta por notificação (padrão de `agent.update_run`).

## Decisões de arquitetura

1. **O orquestrador vive no daemon**, não na UI: continua rodando com a janela fechada, sobrevive a reconexões e é o único dono da fila (garante "uma task, um worker").
2. **Cada etapa = uma thread vinculada à task** (`threads.task_id`, `threads.stage`). Reaproveita `start_turn`, persistência de mensagens, eventos, custo/uso e o `ChatPanel` para exibir logs. Nada de executor paralelo novo.
3. **Artefatos por etapa** (resultado da pesquisa, plano v1..vN, veredito do review, corpo do PR) ficam em `task_artifacts`; o histórico permanece após remover a worktree.
4. **Contrato de saída estruturada**: prompts de cada etapa pedem um bloco final delimitado (`<apex-result>{json}</apex-result>`); o orquestrador extrai — independe do provedor.
5. **Modos de permissão por etapa** (padrões configuráveis): Pesquisa/Planejamento/Review = somente leitura (`plan`); Implementação = escrita na worktree (`auto` no Claude, sandbox `workspace-write` no Codex).
6. **Resolução de configuração** `Task > Projeto > Global` numa função pura no daemon (`resolve_stage_config`), testada isoladamente.
7. **Worktree por task**: `<worktree_root>/<projeto>/task-<n>` com branch `apex/task-<n>-<slug>`, criada só quando a task começa a executar.

## Modelo de dados (novo)

```
tasks(id, number, project_id FK, title, description, base_branch, priority,
      stage, queue_pos, branch, worktree_path, agent_config JSON?,
      review_attempts, pr_number, pr_url, pr_state, error, created_at, updated_at)
task_attachments(id, task_id FK, name, mime, size, path)      -- arquivos copiados p/ data dir
task_artifacts(id, task_id FK, stage, kind, version, content, created_at)
task_events(id, task_id FK, kind, message, created_at)        -- timeline/auditoria
threads + task_id, stage                                       -- ALTER
projects + pipeline_config JSON?                               -- ALTER
settings.app + pipeline { max_concurrent, max_review_attempts, stages{...} }
```

`stage ∈ backlog | todo | research | planning | awaiting_approval | implementing | review | pull_request | done | canceled`, mais um flag `status ∈ queued | running | waiting_human | blocked | error | idle`.

## Fases

### Fase 1 — Fundação de tasks no daemon
- Tabelas `tasks`, `task_attachments`, `task_events`; RPC `task.list/get/create/update/move/reorder/delete`, `task.attach/detach`; evento `task.updated`; `git.branches` (para escolher a branch base).
- UI: Kanban com as raias da pipeline, formulário de criação (título, descrição, projeto obrigatório, branch base, prioridade, status inicial Backlog/To Do, anexos via seletor de arquivos), detalhe da task (drawer) com timeline.
- Importa uma vez as tasks do `localStorage` (como Backlog, sem projeto → pede projeto ao abrir).
- Sem agentes ainda: mover manualmente funciona.

### Fase 2 — Orquestrador, fila e worktrees + Pesquisa/Planejamento/Aprovação
- Módulo `apexd/src/pipeline/`: loop do scheduler, `Semaphore` com `max_concurrent` (alterável a quente; reduzir não interrompe), lock por task, ordenação `priority desc, queue_pos`, recuperação ao reiniciar.
- `apex-git`: `fetch`, validação da base, criação de branch/worktree da task.
- Etapas Pesquisa → Planejamento → Aprovação (não ocupa vaga). Ações do usuário: aprovar, pedir alterações (feedback → plano vN+1), cancelar.
- Configuração global de agentes por etapa (Settings → seção "Pipeline": agente, modelo, effort, modo por etapa; limite de concorrência; limite de tentativas de review).

### Fase 3 — Implementação + Review com loop de correção
- Implementação na worktree seguindo o plano aprovado (+ anexos e feedback de review).
- Review somente leitura com veredito estruturado; reprovação volta para Implementação com o feedback, até `max_review_attempts` → `blocked` aguardando humano.

### Fase 4 — Pull Request, acompanhamento e limpeza
- `apex-git`: `add/commit/push`, `gh pr create` (corpo gerado: resumo, alterações, testes, observações), `gh pr view` (state, mergeable, checks, reviewDecision).
- Watcher de PR por polling (sem ocupar vaga); conflitos/checks falhando/changes requested → volta à etapa correspondente com feedback; merge confirmado → Done.
- Limpeza pós-merge: valida worktree limpa, remove worktree (e branch local); histórico e artefatos preservados. Tasks pausadas/erro mantêm a worktree.

### Fase 5 — Configuração por projeto e por task + polimento
- Overrides de agentes por projeto e por task (UI), indicação visual de qual config está valendo.
- Reordenar fila por drag, filtros por projeto, badges de status do PR no card, custo por task.

## Execução

Cada fase é validada com testes Rust, clippy, Vitest, typecheck/build e conferência visual. Por orientação do usuário, as alterações do Apex permanecem sem commit.

## Riscos

- Headless + escrita: implementação roda sem aprovação interativa; mitigado por worktree isolada, sandbox do Codex e limite de escopo no prompt.
- Eventos podem se perder (`Lagged`): o orquestrador decide por estado persistido + `Done` do runner, nunca só por eventos da UI.
- Anexos de imagem: os agentes recebem o caminho do arquivo copiado na worktree (`.apex/attachments/`, ignorado pelo git); suporte a leitura de imagem depende de cada CLI.
- `gh` precisa estar autenticado; a etapa de PR falha com mensagem clara se não estiver.
