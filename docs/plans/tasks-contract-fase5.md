# Fase 5 — configuração, visibilidade e consumo

Escopo autorizado: editores por projeto/task, configuração efetiva com origem,
badges de PR/checks, consumo por task e refinamento da fila/filtros existentes.
Asaf permanece sem commit. Aprovação e merge dos PRs continuam ações humanas.

- `project.update_meta { id, pipeline_config }` altera somente overrides de
  pipeline (null limpa); preserva aparência e agente padrão do projeto.
- `pipeline.resolve { project_id, project_config?, task_config? }` devolve as quatro etapas com
  opções resolvidas e origem de cada campo. Precedência existente campo a campo:
  Task > Projeto > Global; agente padrão do projeto/app e padrões da CLI/etapa
  completam os valores ausentes. Review sempre em plan, identificado como regra.
- Editores permitem herdar e limpar overrides. Task pode ser configurada antes
  de entrar em To Do; criação persiste a configuração na mesma transação.
  Alterações durante execução valem na próxima etapa, sem reiniciar o turno atual.
- Consumo registrado por thread e também no agregado global, atomicamente.
  Task recebe totais e detalhamento por etapa/agente; registros sobrevivem à
  remoção da worktree. Custo ausente não é apresentado como zero; valores parciais
  são identificados. Consumo histórico sem vínculo por thread não é reconstruído.
- PR/checks são persistidos a partir das consultas e do watcher, exibidos nos
  cards sem consultas de rede por card. Nenhuma aprovação automática.
- Ordenação e filtro por projeto existentes são mantidos; reordenação reflete
  as posições de todos os cards afetados e mudanças de prioridade acordam a fila.

Verificação: contratos RPC, persistência/migração, resolução e fontes, criação
configurada, contabilização e isolamento entre tasks, overrides na UI, badges,
consumo parcial, ordenação/filtro e reconexão. Suites Rust/Vitest, clippy,
typecheck/build e dev atualizado ao final.
