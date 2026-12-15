# Tasks — acesso e revisão humana de Pull Requests

## Comportamento

- Cards na raia Pull Request e o detalhe da task oferecem **Ver PR no app** e
  **Abrir PR no navegador**. Abrir no app mantém o usuário no módulo Tasks.
- Abertura externa passa por comando Tauri que chama o navegador padrão do
  sistema. Apenas URLs HTTP/HTTPS são aceitas; links não viram comandos de shell.
- A tela interna carrega título, autor, branches, descrição, estado, checks,
  decisão de revisão e diff do PR via `gh` autenticado localmente.
- **Aprovar PR** e **Solicitar alterações no PR** enviam a ação explicitamente
  escolhida ao GitHub. Solicitar alterações exige comentário. Erros, incluindo
  recusa de aprovação pelo próprio autor ou falta de autenticação, aparecem na
  tela. Consultar ou abrir o PR não envia uma revisão.
- Se a task ainda não tem número/URL salvos, o app procura o PR pela branch da
  task e persiste o vínculo. A branch retornada precisa coincidir com a da task.
  A consulta preserva o status atual da task; o fluxo de publicação controla a transição para `waiting_human`.
- Sem PR existente, o app mostra que a publicação está pendente. Esta entrega
  é complementada pela publicação automática implementada na Fase 4
  (`tasks-contract-fase4.md`).

## Contrato

Protocolo 9, sem migração de schema adicional:

- `task.pr { id } -> PrDetail`: encontra o PR, salva número/URL/estado, emite
  `task.updated` e retorna metadados, checks e diff.
- `task.pr_review { id, event: "approve" | "request_changes", body? } -> null`:
  exige PR vinculado e aberto, valida feedback, envia a revisão e registra
  `pr_review_sent` na timeline. Falha remota não registra sucesso.
- Comando Tauri `open_external_url { url }`: abre no navegador do sistema.

## Validação

- `SHELL=/bin/bash cargo test --workspace`: 157 passaram; 2 ignorados pela suíte.
- `npm test`: 109 passaram.
- `npm run typecheck`, `npm run build`, clippy com `-D warnings`: passaram.
- `git diff --check` e formatação dos arquivos Rust alterados: passaram.
- Testes de backend usam uma CLI GitHub simulada em arquivos temporários,
  sem chamadas ou revisões em PRs reais. Cobrem resolução pela branch, vínculo
  persistido, checks dos tipos CheckRun/StatusContext, validação de feedback,
  branch divergente e falha remota sem evento de sucesso.
- Testes frontend cobrem os dois acessos, análise no modal, envio explícito de
  aprovação/feedback, descoberta sob demanda e erro de PR ainda não publicado.
- Testes de abertura externa verificam comando nativo, fallback no navegador e
  recusa de protocolos não web. Não abrem um navegador real durante a suíte.

Alterações mantidas sem commit. Ambiente dev isolado em `/tmp/apex-phase3-dev`.
