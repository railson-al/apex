# Fase 5 — validação

Implementada em 2026-12-05, mantendo as alterações do Asaf sem commit.

## Entregas

- Overrides por projeto (engrenagem na Home ou filtro do Kanban → Agentes do projeto) e por task (criação e detalhe → Agentes da task).
- Prévia da configuração efetiva e origem de cada campo, com herança Task > Projeto > Global. Review permanece em modo plan. Alterações valem na próxima etapa.
- `project.update_meta` preserva os demais metadados; `pipeline.resolve` permite prévia sem persistir, inclusive com `project_config` ainda não salvo. Protocolo 11.
- Criação da task e configuração em uma transação, antes de a fila executar.
- Consumo por thread persistido e agregado por task, etapa e agente. Registro e agregado global são atômicos; a UI recebe atualização ao registrar uso.
- Migrações aditivas `thread_usage` e `task_pr_summary`. Dados continuam disponíveis após remover a worktree. Uso histórico sem registro por thread aparece como não informado; custo ausente não vira zero e custo parcial é identificado.
- Badges de PR, review e checks usam snapshots persistidos, sem consulta de rede por card.
- Reordenação publica todas as posições afetadas; falha desfaz a ordem otimista completa. Respostas de mutações respeitam o filtro atual de projeto. Mudança de prioridade acorda o scheduler.
- Consultar PR existente preserva o status da task, evitando pular publicação quando ainda está na fila.

## Verificação

- Rust: 176 testes passaram; 2 testes já ignorados pelo projeto.
- Frontend: 117 testes passaram (11 arquivos).
- Clippy do workspace e todos os targets com `-D warnings`, typecheck, build da UI e build do daemon passaram.
- `git diff --check` e rustfmt dos arquivos Rust alterados passaram. A formatação global tem diferenças preexistentes fora deste escopo.
- Regressões reproduzidas antes da correção: configuração inválida legada, rollback da fila, vazamento entre filtros, consulta de PR alterando status, notificações de posições e atualização do consumo no detalhe.
- Conferência visual com componentes reais e API mockada: editor de projeto com campos legíveis, corpo rolável e ações visíveis. Formulário de criação também limita altura e permite rolagem com overrides expandidos.
- Dev nativo reiniciado em `asaf-phase3-dev.service`: HTTP 200 em `localhost:1420`, daemon respondendo protocolo 11. Consultas reais de tasks e das quatro configurações efetivas passaram; a task histórica conserva seus dados e informa quatro threads sem consumo disponível.

Os testes não aprovam nem fazem merge de PRs reais; essas ações continuam com o usuário.
