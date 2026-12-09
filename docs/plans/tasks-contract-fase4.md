# Fase 4 — publicação e acompanhamento do PR

Implementação autorizada: commit, push e criação automática do PR após Review.
O repositório do Asaf continua sem commit; commits automáticos pertencem às
worktrees das tasks.

- `pull_request/queued` ganha handler: valida worktree/branch, consulta PR
  existente, adiciona alterações (exceto `.asaf/`), faz commit se necessário,
  envia a branch para `origin` sem force e cria ou reaproveita o PR.
- Título e corpo usam demanda, implementação, testes reportados e review.
  Corpo enviado por stdin, sem interpolar conteúdo em comandos de shell.
- Retomadas não repetem commit sem mudanças nem duplicam PR. Falhas deixam
  `pull_request/error`, preservando worktree e checkpoints no histórico.
- Publicação termina em `pull_request/waiting_human`, com URL e número salvos.
- Watcher periódico não ocupa vaga de agente. Checks falhos, conflitos e
  changes requested retornam à implementação com artefato `pr_feedback`;
  o mesmo feedback no mesmo head não reinicia o ciclo repetidamente.
- Merge confirmado leva a Done. Remove worktree e branch local apenas se a
  worktree estiver registrada, na branch esperada, limpa e no head do PR.
  Alterações locais posteriores são preservadas, com explicação na timeline.
- PR fechado sem merge fica bloqueado para intervenção humana.
- Cancelar não desfaz commits, pushes ou PRs que já tenham sido publicados.
  O worker verifica a posse antes de cada nova operação externa.

Validação: Git e remote bare locais; GitHub simulado. Cobrir criação, reuse,
falha de push/create e retry, reinício, ausência de mudanças, branch incorreta,
anexos excluídos, acompanhamento e limpeza segura. Ao final atualizar o dev;
tasks reais que já aguardam publicação passam a ser processadas automaticamente.
