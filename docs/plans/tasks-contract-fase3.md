# Contrato — Fase 3: Implementação e Review

Complementa a Fase 2. Sem commits nesta entrega, conforme solicitado.

- Aprovar o plano habilita `implementing/queued`. O scheduler executa
  Implementação → Review na mesma vaga e na worktree já criada.
- Implementação recebe demanda, anexos, pesquisa, último plano aprovado e,
  quando houver, último review reprovado. Deve implementar e testar sem
  commit, push ou PR. Persiste o resumo como artefato `implementation`.
- Review recebe plano, resumo da implementação e demanda; examina os arquivos
  e as alterações na worktree, incluindo arquivos novos. É sempre somente
  leitura (`permission_mode=plan`, inclusive se houver override de escrita).
- A resposta do review termina em exatamente um bloco:
  `<asaf-result>{"verdict":"approved|changes_requested","summary":"...","findings":["..."]}</asaf-result>`.
  Resumo obrigatório; reprovação exige ao menos um achado não vazio. Saída
  ausente, ambígua ou inválida é erro da etapa, nunca aprovação implícita.
- Cada review válido incrementa `review_attempts`. Aprovação leva a
  `pull_request/queued`; não há execução de PR na Fase 3.
- Reprovação volta a `implementing/running`, com feedback, enquanto o número
  de reviews for menor que `max_review_attempts` (lido a cada conclusão).
  Ao atingir o limite, fica em `review/blocked`, libera vaga e preserva worktree.
- `task.retry` em `review/blocked` é a retomada humana: zera o contador e
  recoloca Implementação na fila, mantendo os artefatos e o feedback. Em
  `error`, repete a etapa atual e preserva o contador.
- Artefato, contador, transição e eventos da conclusão são gravados numa
  transação SQLite para que reinícios não repitam um veredito já aplicado.
- Cancelamento, posse do worker, concorrência e recuperação após reinício
  seguem as garantias da Fase 2.
- UI: histórico de implementações/reviews, contador de reviews e indicação
  da retomada de uma task bloqueada. Sem novo editor de configuração.

## Validação planejada

Testes de integração com Git/worktrees reais e CLI substituída por fixtures:
aprovação até PR; rejeição e correção; limite/bloqueio e retomada; veredito
inválido; falha e retry em ambas as etapas; cancelamento; reinício; opções
de agente por etapa; persistência e atomicidade. Testes frontend para o
histórico e a ação de retomar. Suíte Rust, clippy, typecheck e Vitest ao final.
