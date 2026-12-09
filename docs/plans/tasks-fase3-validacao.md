# Validação — Tasks, Fase 3

Contrato: `tasks-contract-fase3.md`. Alterações mantidas sem commit.

## Entrega

- Scheduler executa Implementação e Review na worktree da task, após aprovação.
- Prompts incluem plano aprovado, contexto, anexos, resumo da implementação e
  feedback de correção. Implementação não deve fazer commit, push ou PR.
- Review usa modo `plan`, mesmo quando configurado um override de escrita.
- Veredito estruturado validado; respostas inválidas geram erro, sem aprovação
  implícita nem consumo de tentativa. Respostas completas ficam nas threads.
- Reprovação retorna à implementação; limite gera `review/blocked` e libera a
  vaga. Retomada humana reinicia o ciclo com contador zerado e histórico preservado.
- Falha do agente repete apenas a etapa atual no retry, mantendo o contador.
- Conclusões persistem artefato, contador, transição e eventos na mesma transação.
  Threads de outra task e resultados já aplicados são recusados.
- UI exibe implementações e reviews versionados em Resultados, achados e contador.
  Novas threads de etapas ficam disponíveis nos logs assim que começam.
- Protocolo atualizado para 8 nos clientes e daemon.

## Verificações

- `SHELL=/bin/bash cargo test --workspace`: **151 passaram**, 2 ignorados pela suíte.
  Inclui **23 testes da pipeline**, com Git/worktrees reais em diretórios temporários
  e CLIs substituídas por fixtures/processos locais.
- `cargo clippy --workspace --all-targets -- -D warnings`: passou.
- `npm run typecheck`: passou.
- `npm test`: **101 passaram**.
- `npm run build`: passou (aviso existente de chunk maior que 500 kB).
- `rustfmt --check` nos arquivos Rust alterados e `git diff --check`: passaram.

Os novos testes de fluxo falharam antes dos handlers; os testes de UI falharam
antes de Resultados/Retomar e antes da atualização dos logs por `thread.state`.
O teste de rollback força uma falha SQLite após inserir o artefato e comprova
que nem o artefato, nem os eventos, nem o contador ficam parcialmente gravados.
O teste de reinício cobre ambas as etapas, reutilizando a worktree e o plano.

A suíte usa Bash por causa do teste de terminal preexistente que envia sintaxe
de Bash; rodá-lo com o shell Fish deste ambiente falha. Não foram chamadas CLIs
reais de agentes nos testes automatizados.

## Verificação manual

Ambiente dev com dados em `/tmp/asaf-phase3-dev/data` e socket
`/tmp/asaf-phase3-dev/asafd.sock`, separado dos dados usuais. Vite na porta 1420;
o app desktop é o cliente completo, pois o navegador comum não tem a ponte Tauri.

Para exercitar: registrar projeto → criar task em To Do → aguardar pesquisa/plano
→ aprovar → acompanhar Implementação e Review → consultar Resultados e Execuções.
A execução manual usa as CLIs locais e suas autenticações usuais.

Após aprovação do Review, a task aguarda em `pull_request/queued`. Criar PR,
acompanhar checks/merge e limpar worktrees continua reservado à Fase 4.
