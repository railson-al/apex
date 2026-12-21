# Plano de desenvolvimento: v1 no Linux

Base: `Apex especificação da v1.md` e as 13 telas em `telas/` (3 telas-base, as outras são estados delas).
Contrato de tipos: `crates/core/src/model.rs`. Só o gestor altera o contrato.

## Escopo

Entra: Claude Code e Codex, várias contas, threads, quadro de 7 etapas, painel (Arquivos, Git, PR, Terminal), configurações, pt-BR e inglês, bandeja, `.deb` e AppImage.

Fora desta entrega: Windows e macOS (o código fica isolado em `core::platform`), comparação com GPUI (só decide o Windows), assinatura de pacotes e atualização automática (dependem de repositório publicado e chaves).

## Fases

| Fase | Entrega | Quem | Depende de |
| --- | --- | --- | --- |
| 0 | Contrato, protocolos sondados nos CLIs reais, fixtures, telas no repositório | gestor | |
| 1a | Workspace Rust, erros, plataforma (processos, PATH), agente falso | Sonnet | 0 |
| 1b | App React: estilos, i18n, peças comuns, store, backend de demonstração | Sonnet | 0 |
| 2a | Armazenamento, contas, cofre, exportação | Sonnet | 1a |
| 2b | Adaptadores de Claude Code e Codex | Sonnet | 1a |
| 2c | Git, worktree, PR, arquivos, terminal | Sonnet | 1a |
| 2d | Tela de Threads | Sonnet | 1b |
| 2e | Quadro e Configurações | Sonnet | 1b |
| 3a | Motor: threads, fila, vagas, quadro, retomada. CLI | Sonnet | 2a, 2b, 2c |
| 3b | Casca Tauri: comandos, eventos, janela, bandeja, avisos | Sonnet | 1a, 1b |
| 4 | Integração, comparação visual com as telas, medição, revisão e correções | gestor + Sonnet | 3 |

Cada fase só fecha depois que o gestor roda as verificações do `AGENTS.md` e lê o código.

## Divisão do código

```
crates/core/src/
  model.rs      contrato (gestor)
  error.rs      Error com thiserror
  platform/     1a  processos em grupo, PATH do shell de login, pastas
  store/        2a  SQLite, migrações, registros brutos, uso, exportação
  accounts.rs   2a  contas, cofre, login pelo programa oficial
  agent/        2b  mod.rs (contrato do adaptador), claude.rs, codex.rs
  git/          2c  status, diff, commit, worktree, gh
  files.rs      2c  uma pasta por vez, observador
  terminal.rs   2c  portable-pty
  engine/       3a  Engine: threads, fila, quadro
crates/fake-agent/  1a  binário que imita os dois protocolos
crates/cli/         3a
apps/desktop/src-tauri/  3b
apps/desktop/src/        1b, 2d, 2e
```

## Contrato do adaptador (2b entrega, 3a consome)

```rust
pub struct SessionConfig {
    pub program: PathBuf, pub cwd: PathBuf,
    pub env: AgentEnv,               // pasta da conta e chave; Debug nunca mostra a chave
    pub model: String, pub effort: Option<String>,
    pub access: Access,              // ReadOnly | Ask | AutoEdit | Sandboxed
    pub resume: Option<String>,      // id da sessão do provedor
}
pub enum AgentEvent {
    SessionStarted { session_id }, TextDelta(String), TextEnd,
    ToolStarted(ToolCall), ToolFinished { id, status, added, removed },
    Permission { id, activity, detail },
    Limit { resets_at: Option<Millis> }, LimitCleared,
    TurnEnded(TurnEnd /* Completed | Interrupted | Failed(String) */), Exited,
}
Session: async send(text), answer(id, decision), interrupt(), shutdown()
spawn(provider, config) -> Result<(Session, mpsc::Receiver<AgentEvent>)>
probe(provider, program, env) -> Result<Probe { logged_in, models }>
```

Acesso por provedor:

| Acesso | Claude Code | Codex | Uso |
| --- | --- | --- | --- |
| ReadOnly | `--tools` só de leitura e web, `--strict-mcp-config`, hooks desligados | `read-only`, aprovação `never` | Searching, Planning, “Só conversa” |
| Ask | `--permission-mode default` | `read-only`, aprovação `on-request` | “Pergunta antes de editar” |
| AutoEdit | `--permission-mode acceptEdits` | `workspace-write`, `on-request` | “Edita sem perguntar” e “Acesso total” (padrão das threads) |
| Sandboxed | `acceptEdits` + sandbox do Claude Code com comando liberado só dentro dele | `workspace-write`, `on-request` | Implementation e Review |

Na etapa Implementation o agente edita e roda comandos sem perguntar, mas só dentro do sandbox do próprio provedor. O que precisar sair dele vira pedido de permissão. Em “Acesso total” o provedor pede como sempre e o núcleo responde “permitir”, menos a pedidos que fazem `git push` ou usam o `gh`; nas etapas só de leitura só leitura é respondida assim. O Claude das etapas com sandbox também roda com variáveis que fazem o git recusar push (`pushInsteadOf`); o Codex não, porque ele tira do ambiente as variáveis com `KEY` no nome.

## API do motor (3a entrega, 3b e a UI consomem)

Um método assíncrono por comando, com o mesmo nome no Tauri:

```
snapshot() -> Snapshot
thread_items(thread_id, before_seq?, limit) -> Vec<Item>
add_project(path) -> Project | trust_project(id) | remove_project(id) | set_allowed_accounts(id, accounts?)
connect_account(provider, kind, name, key?) -> Account | cancel_login(id)
set_account_slots(id, slots) | disconnect_account(id)
create_thread(NewThread) -> Thread | send_message(thread_id, text) | stop_thread(id) | delete_thread(id)
set_thread_selection(id, Selection) | set_thread_permission(id, Permission)
answer_permission(thread_id, request_id, PermissionDecision)
create_task(NewTask) -> Thread | move_task(id, Stage, position?) | approve_plan(id) | approve_review(id)
request_plan_change(id, text) | return_task(id, text?) | merge_pr(id) | resume_thread(id)
open_thread(id?)   observa a pasta só da thread aberta
git_status(id) | file_diff(id, path) | commit(id, message) | list_dir(id, path)
pr_refresh(id) -> PullRequest? | pr_file_diff(id, path)
terminal_open(thread_id, cols, rows) -> TerminalId | terminal_write | terminal_resize | terminal_close
update_settings(Settings) | update_board(project_id?, BoardConfig?)
data_usage() | clean_worktrees() | export_data(path) | delete_all_data()
account_usage(id) -> AccountUsage   sob demanda, nunca em segundo plano
refresh_models(provider?) | update_program(provider) -> ProgramUpdate   o atualizador oficial; recusa com agente rodando
subscribe() -> eventos; quem ficar para trás recebe Reload
```

## Decisões tomadas onde a spec deixava dúvida

1. **Só dois provedores na tela.** O protótipo mostra cinco; a spec diz que a v1 tem dois. “Adicionar outro provedor” não aparece, porque não faria nada.
2. **O núcleo faz o commit no fim da Implementation**, com a mensagem escrita pelo agente. O sandbox bloqueia a pasta `.git` do projeto, que fica fora do worktree.
3. **Merge feito no GitHub:** nada fica consultando o GitHub. O app confere quando a janela ganha foco e quando a thread ou o quadro abre.
4. **Threads avulsas** trabalham, por padrão, na pasta do projeto e na branch atual. Ao começar, o usuário pode escolher outra branch da pasta ou uma nova worktree (branch `apex/<nome>`). Tarefas sempre têm worktree.
   - A worktree parte, por padrão, da branch padrão do `origin`, atualizada antes com `git fetch`; se o fetch falhar, nada é criado. Sem remoto, parte da branch padrão local. As Configurações escolhem o padrão (vale também para tarefas) e cada thread pode trocar a base.
5. **Telas que o protótipo não tem** e o app precisa: adicionar projeto, confiar no projeto, pedido de permissão e primeira abertura. Seguem os mesmos estilos do cartão de plano e dos diálogos.
6. **Conta que já existe:** na primeira abertura, se o `claude` ou o `codex` da pasta padrão já estiver logado, ele entra como conta. Contas novas ganham pasta própria.
7. **`gh` é exigido** para PR, como está na tabela de bibliotecas da spec.

## Aceite desta entrega

Os critérios da spec que valem no Linux, mais:

- [ ] As 13 telas comparadas lado a lado com o app, nos temas claro e escuro
- [ ] Verificações do `AGENTS.md` verdes
- [ ] Memória e CPU medidas e registradas contra as metas

## Achados da sondagem dos CLIs reais (20/12/2026)

Claude Code 2.1.353 e Codex 0.179.0, no Ubuntu 26.04.

- **O sandbox do Claude Code falha neste Ubuntu.** Com `kernel.apparmor_restrict_unprivileged_userns=1`, todo comando dentro dele dá erro de `setgroups`. Funciona com `network.allowAllUnixSockets`, mas isso abre o `docker.sock` e o barramento da sessão. Por isso o app também nega a leitura de `/run/docker.sock`, `/run/user`, `/run/dbus`, `/run/containerd` e `/run/podman`. Testado: grava dentro da pasta, não grava fora e não alcança os sockets.
- A lista de modelos do Claude vem do pedido `initialize`, sem gastar cota. A do Codex vem de `model/list`.
- Os dois informam o limite de uso e a hora em que ele volta.
