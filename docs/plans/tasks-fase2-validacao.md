# Validação — Tasks, Fase 2

Data: 2026-12-05. Contrato: `tasks-contract-fase2.md`.

## Implementado

- Fila no daemon, prioridade e limite de concorrência configurável sem reinício.
- Worktree e branch por task, cópia de anexos e exclusão de `.apex/` do Git.
- Pesquisa → Planejamento → Aprovação, com threads vinculadas e artefatos versionados.
- Aprovação, feedback com replanejamento, cancelamento e retry.
- Recuperação de tasks em execução após reinício.
- Configuração global por etapa e resolução Task > Projeto > Global no backend.
- Interface de status, versões de plano, aprovação, feedback e logs por etapa.

## Correções na revisão

1. Reordenar na mesma raia preserva status e erro. Antes, `move_task` redefinia
   ambos mesmo sem mudança de raia, interrompendo tasks em execução. Dois testes
   de regressão falharam antes da correção e passaram depois.
2. Criar uma task em To Do com anexos primeiro a salva no Backlog, envia todos
   os arquivos e só então a coloca na fila. Se um envio falhar, permanece no
   Backlog e mostra o erro. Dois testes de regressão falharam antes da correção
   e passaram depois.

## Verificação

- `SHELL=/bin/bash cargo test --workspace`: 141 testes passaram e 2 foram
  ignorados pela suíte, incluindo os
  15 testes de integração da pipeline. Os agentes são substituídos por fixtures;
  Git e worktrees são reais, em repositórios temporários.
- `npm run typecheck`: passou.
- `npm test`: 98 testes passaram.
- `npm run build`: passou, com aviso de bundle maior que 500 kB.
- `cargo clippy --workspace --all-targets -- -D warnings`: passou.
- `rustfmt --check` nos arquivos Rust alterados: passou. O check global também
  encontra diferenças de formatação preexistentes em arquivos fora desta mudança.
- `git diff --check`: passou.

A execução inicial dos testes Rust com o shell Fish deste ambiente falhou em
`terminal_roda_shell_na_worktree_e_encerra`: o teste usa aritmética de Bash.
A suíte completa passou ao definir Bash apenas para o comando de teste.

O frontend havia sido conferido visualmente com o harness mockado na sessão
anterior. Nesta retomada, Chrome DevTools não conseguiu abrir o navegador por
falta de servidor X; não houve nova validação visual.

## Limite da fase

Aprovar coloca a task em `implementing/queued`. A execução de Implementação e
Review pertence à Fase 3 e ainda não tem handler. PRs e limpeza são da Fase 4;
os editores de overrides por projeto/task e demais polimentos são da Fase 5.
