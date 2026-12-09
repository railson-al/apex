# Validação — Tasks, Fase 4

Contrato: `tasks-contract-fase4.md`. Código do Asaf mantido sem commit.

## Publicação automática

- Saída do Review aprovada passa a publicação `pull_request/queued`.
- Valida que a worktree é registrada, distinta da raiz do projeto e está na
  branch da task. Recusa branches inesperadas e conflitos não resolvidos.
- Faz stage das alterações respeitando os ignores e excluindo `.asaf/`.
  Recusa anexos dessa pasta que tenham sido incluídos no index.
- Cria commit apenas quando há alterações; envia a branch a `origin` sem force.
- Cria o PR com base/head explícitos e título/corpo derivados da demanda,
  implementação, testes reportados e review. Corpo enviado por stdin.
- PR existente na mesma branch/base é reaproveitado. Retry após falha de push
  ou criação preserva os commits existentes, sem publicação duplicada.
- Salva número, URL, estado e artefato `pr_body`; libera a vaga e aguarda humano.

## Acompanhamento

- Polling a cada 30 segundos por padrão, sem ocupar vagas de agente.
- Checks falhos, conflitos e mudanças pedidas retornam à implementação com
  `pr_feedback`, também disponível na aba Resultados.
- O feedback técnico é deduplicado por conteúdo/head. Reviews humanos já
  processados não são reaplicados a cada novo head enquanto aguardam reavaliação.
- Checks pendentes não reiniciam o desenvolvimento. PR fechado sem merge
  bloqueia a task para intervenção humana.
- Merge confirmado leva a Done. Limpeza exige worktree limpa e head local igual
  ao head do PR; preserva arquivos/commits locais posteriores e registra o motivo.
  Somente worktree e branch local da task são removidas; histórico é preservado.
- Reinícios reconciliam PR já criado remotamente e retomam limpeza interrompida.

## Evidências

- `SHELL=/bin/bash cargo test --workspace`: **171 passaram**, 2 ignorados pela suíte.
- **14 testes de publicação/acompanhamento**, com Git, commits, worktrees e
  remotes bare reais locais; GitHub substituído por fixture executável.
- Cobertura: publicação sem anexos, push recusado, create recusado, retry,
  PR existente, reinício entre criação e persistência, ausência de mudanças,
  branch incorreta, cancelamento, merge/limpeza, alterações e commits locais,
  checks pendentes/falhos, conflitos e reviews humanos sem ciclos duplicados.
- `npm test`: **110 passaram**, incluindo estado Publicando PR e feedback no histórico.
- Typecheck, build frontend, clippy com `-D warnings`, formatação dos arquivos
  alterados e `git diff --check`: passaram.

Testes automatizados não publicaram PRs reais. A atualização do dev habilita a
fila real existente em `/tmp/asaf-phase3-dev`, conforme a autorização para a
publicação automática das tasks. O teste de terminal preexistente requer Bash.

Cancelar interrompe próximas operações, mas não desfaz efeitos remotos já
concluídos. Nenhuma etapa faz merge automático do PR.

## Verificação no dev

Após atualizar o daemon para protocolo 10, a task existente “Aprimorar tela de
logs da aplicação” foi publicada automaticamente no projeto win-scheduler-rust:
https://github.com/railson-al/win-scheduler-optimized/pull/1

O daemon confirmou `pull_request/waiting_human`, PR #1, URL persistida e erro nulo.
Vite respondeu HTTP 200. O repositório do Asaf permanece sem commit.
