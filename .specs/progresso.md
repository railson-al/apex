# Progresso da v1 no Linux

Atualizado em 21/12/2026. Baseado em `plano-v1-linux.md`. O trabalho está na branch `fix/achados-da-revisao`, a partir do commit `591af51`. Nada foi enviado ao remoto.

## Estado da árvore

Na parada, tudo verde:

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`: 300 testes, 3 vezes seguidas sem falha
- `pnpm -C apps/desktop check`: 121 testes

## Fases

| Fase | Estado | Observação |
| --- | --- | --- |
| 0. Contrato, sondagem dos CLIs, fixtures, telas | Feita | `model.rs`, fixtures sem dados pessoais, 13 telas em `.specs/telas/` com PNGs |
| 1a. Workspace, erros, plataforma, agente falso | Feita | |
| 1b. Base do app React | Feita | |
| 2a. Armazenamento, contas, cofre, exportação | Feita | |
| 2b. Adaptadores Claude Code e Codex | Feita | Turnos dobrados do Claude conferidos no CLI real |
| 2c. Git, worktree, PR, arquivos, terminal | Feita | |
| 2d. Tela de Threads | Feita | |
| 2e. Quadro e Configurações | Feita | |
| 3a. Motor e CLI `apex` | Feita | 41 testes do motor, 4 da CLI |
| 3b. Casca Tauri | Feita | Comandos, eventos, janela, bandeja, avisos, CSP, logs, `.deb` e AppImage gerados |
| 4. Integração, comparação, medição, revisão | Em andamento | Ver abaixo |

## Fase 4: feito

- **Comparação visual:** as 13 telas foram comparadas lado a lado com os PNGs, no tamanho de referência. As diferenças de camadas, espaçamento e altura do composer foram corrigidas. As comparações estão no scratchpad da sessão, em `visual/cmp_*.png`.
- **Plataforma:** o tratamento de SIGTERM e SIGINT saiu do `shell.rs` e foi para `core::platform::termination_signal()`.
- **Teste intermitente:** `the_users_own_login_is_adopted_...` dependia da ordem das contas e foi corrigido.
- **Memória e CPU medidas:**

  | Estado | Medida | Meta |
  | --- | --- | --- |
  | Janela, X11 | 134 MB | 150 MB |
  | Janela, Wayland | 181 MB | 150 MB |
  | Janela, Wayland com `WEBKIT_DISABLE_DMABUF_RENDERER=1` | 131 MB | 150 MB |
  | Bandeja | 86–90 MB privados, 36 MB anônimos | 60 MB |
  | CPU parado | 0,2% | 1% |
- **Revisão independente:** fez 6 achados e 3 detalhes, todos fechados. Ver abaixo.

## Achados da revisão

Todos fechados.

| # | Achado | Como ficou |
| --- | --- | --- |
| 1 | Encerramento lento deixava agentes órfãos | Runs e terminais encerram juntos |
| 2 | Bloqueio de `git push` do Claude contornável | Sintaxe conferida na [doc oficial](https://code.claude.com/docs/en/permissions): `*` vale em qualquer posição. Faltava `Bash(git * push)`, porque o ` *` final só casa com o comando sem argumentos quando é o único curinga. O core compara `refs/heads/<padrão>` e `refs/remotes/origin/<padrão>` antes e depois de cada etapa e falha a etapa se algum mudou (`git/guard.rs`) |
| 3 | Mensagem enviada a uma tarefa que encerra a etapa se perdia | O pipeline esvazia a fila antes de terminar e segue com a mensagem |
| 4 | Parar durante commit ou push deixava a tarefa em Rodando | Parar cancela o push e o PR na hora. O commit termina, e a tarefa para antes da próxima etapa. Se o run precisar ser abortado, o status também é acertado. Dá para retomar a publicação |
| 5 | `remove_project`, `delete_all_data` e `clean_worktrees` sem a trava da thread | Pegam a trava. Nada novo nasce num projeto que está sendo removido |
| 6 | Tarefa sem worktree caía no checkout principal | Commit e terminal são recusados. O Git da tarefa aparece vazio |
| detalhe | Login duplo da mesma conta | O segundo pedido não faz nada enquanto o primeiro roda |
| detalhe | Remoção de worktree apagava arquivos ignorados | Arquivo ignorado (`.env`) impede a remoção. Pasta ignorada (`target/`, `node_modules/`) não impede |
| detalhe | Review roda em sandbox com escrita | Está de acordo com a spec ("ler e rodar testes"), porque os testes precisam escrever. O core agora falha a etapa se o Review mudar arquivo rastreado ou o HEAD |

Achados no caminho, também corrigidos:

- A CLI ignorava SIGTERM e não reagia a sinais durante um pedido de permissão.
- O ícone da bandeja só aparecia na primeira vez.
- `Store::close` voltava antes de fechar a conexão, o que tornava um teste instável.
- O teste do quadro padrão dependia de qual conta respondia primeiro.

## Conferido à mão em 21/12/2026

`pnpm -C apps/desktop tauri dev` com o agente falso, numa sessão GNOME 50 sem tela (Wayland), com pastas e D-Bus próprios:

- tarefa do To do ao PR aberto, com aprovação do plano pela interface;
- fechar com agente rodando: o aviso e o ícone aparecem e o agente continua;
- reabrir pelo menu da bandeja e por uma segunda execução;
- "Sair" e SIGTERM no app: nenhum agente sobra;
- fechar sem agentes encerra o app;
- CLI: Ctrl+C e SIGTERM, com o agente trabalhando e num pedido de permissão, sem agente nem neto órfão.

## Auditoria do MVP

Tudo corrigido, com teste:

| # | Achado | Como ficou |
| --- | --- | --- |
| 1 | A primeira mensagem sumia quando não havia modelo para escolher | O texto fica e a tela diz o que fazer |
| 2 | Dava para mesclar o PR antigo enquanto a versão nova era feita | A tela não oferece e o core recusa |
| 3 | Trocar o modelo na conversa de uma tarefa não tinha efeito | Vale para a etapa em que a próxima execução começa |
| 4 | Tarefa na fila não tinha como parar | "Parar" aparece na conversa e no quadro |
| 5 | Repositório sem commit, remoto ou `gh` só falhava no fim | A tarefa espera antes da primeira etapa e diz o que falta |
| 6 | Login novo sem link nem explicação de falha | O link aparece na linha da conta, só em memória, e a falha mostra o motivo |
| 7 | Mudança sem commit após mesclar não aparecia no quadro | A tarefa fica no quadro com o caminho da pasta |

Contas mostram e-mail e plano, lidos dos programas oficiais, e aceitam apelido e cor. O e-mail não vai para logs nem para a exportação.

Decisões: licença Apache 2.0 e nome Apex.

## O que falta

1. Rodar com cuidado com Claude e Codex reais.
2. Ajustar a meta de memória ou o empacotamento:
   - a bandeja passa de 60 MB;
   - no Wayland puro a janela passa de 150 MB, e as variáveis do WebKit teriam de ir num lançador ou no `.desktop`;
   - o AppImage tem 87 MB contra a meta de instalador de 20 MB, porque leva o WebKit. O `.deb` tem 5,7 MB.

## Lacunas conhecidas, sem correção planejada na v1

- A checagem de remoto e `gh` só acontece antes da primeira etapa e não testa se o `gh` está logado.
- Um login que falha só aparece em Configurações, Provedores.
- Se a janela estiver fechada na bandeja durante um login, o link não chega à tela.
- A checagem do branch padrão não sabe quem o mudou. Se o usuário fizer `commit`, `pull` ou `fetch` que mova o padrão durante uma etapa, a etapa falha e precisa ser retomada.
- Um push feito direto para uma URL, sem passar por `origin`, não muda as refs locais e não é visto pela checagem.
- Uma mensagem entregue ao provedor no instante em que ele termina o turno ainda pode ser descartada com a sessão.
- Se o app cair ou fechar no meio de um commit, um `index.lock` pode sobrar no worktree.
- Com duas contas na primeira abertura, o quadro padrão usa a que informar os modelos primeiro.
- O console da interface registra um erro de permissão do plugin de avisos (`is_permission_granted`). Os avisos funcionam, porque saem pelo Rust.
- Clicar no aviso não abre a thread certa: o plugin do Tauri não tem callback de clique no desktop.
- Só o tamanho da janela é lembrado, não a posição.
- O quadro padrão nasce da primeira conta e não se refaz quando um segundo provedor é adicionado.
- Tarefa mesclada fica em `stage=Done` e `Status::Done`. A UI esconde pelo `pr.state`.
- A retomada de uma etapa interrompida só manda "continue". O teste confere que roda de novo, não que conclui.
- Itens de dados de demonstração diferem das telas de referência (`PrCheck` sem campo de detalhe, nomes de provedores).

## Fora da v1

- Windows e macOS
- Comparação com GPUI
- Assinatura e atualização automática
- Interface para excluir thread
- Workflow de CI
- Teste automático de regressão de desempenho
