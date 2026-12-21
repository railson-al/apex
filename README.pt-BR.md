# Apex

**Coloque o Claude Code e o Codex para trabalhar em paralelo e entre em cena só quando importa.**

O Apex é um aplicativo de código aberto para desktop que roda os agentes de código oficiais (Claude Code e Codex) na sua própria máquina, com as suas próprias assinaturas. Converse com eles em threads ou entregue tarefas num quadro, onde cada tarefa passa por pesquisa, um plano que você aprova, implementação e uma revisão independente, e termina como pull request.

![Apex: uma thread com seus arquivos, o agente trabalhando e a mudança que ele está fazendo](docs/images/threads.pt-BR.png)

## Por que o Apex

- **Vários agentes, um lugar só.** Várias tarefas rodam ao mesmo tempo, cada uma na sua própria worktree do Git, sem atrapalhar umas às outras nem a sua pasta de trabalho.
- **Você decide, ele faz o resto.** Com acesso total (o padrão), o agente não pergunta nada enquanto trabalha. Ele para por você duas vezes: para aprovar o plano e no fim, com o pull request.
- **Uma segunda opinião em toda mudança.** A etapa de Review, que pode rodar em outro modelo ou provedor, lê a mudança e devolve quando algo está errado. O que ela não consegue checar de dentro da sandbox (suas credenciais, um serviço real, um navegador) vira um checklist no PR, em vez de uma volta sem fim.
- **Suas assinaturas, suas contas.** Conecte várias contas do Claude e do Codex, dê a cada uma um apelido e uma cor e veja quanto de cada plano já foi usado. As tarefas fazem fila por conta e podem passar para uma conta reserva quando uma chega ao limite.
- **Leve na sua máquina.** O motor é escrito em Rust. Feche a janela com agentes trabalhando e o app descarta o navegador embutido, deixando só o motor atrás de um ícone na bandeja.
- **Nada escondido.** Sem telemetria. Os agentes são os programas oficiais, sem modificação. As chaves ficam no chaveiro do sistema.

## Como funciona

### O quadro: da ideia ao pull request

Escreva o que precisa e coloque na fila. O Apex leva a tarefa por quatro etapas, com o modelo que você escolher para cada uma:

1. **Searching** lê o código e junta o que a tarefa precisa. Só leitura.
2. **Planning** escreve os passos, os arquivos e os testes. Só leitura. Você aprova o plano ou pede mudanças.
3. **Implementation** faz a mudança na worktree da tarefa e cria o commit.
4. **Review** confere a mudança e aprova ou devolve para Implementation, dizendo o que corrigir.

Quando a revisão aprova, o Apex envia a branch `apex/` da tarefa e abre o pull request com o plano, o resumo e a revisão. Os agentes nunca fazem push: quem faz é o Apex, e nunca na sua branch principal.

![O quadro, com tarefas em todas as etapas](docs/images/board.pt-BR.png)

| Aprove o plano antes de qualquer código | Quando a revisão insiste no não, você decide |
| --- | --- |
| ![Um plano esperando aprovação](docs/images/plan.pt-BR.png) | ![Uma tarefa parada pela revisão, com pontos em aberto, verificações manuais e "Aprovar mesmo assim"](docs/images/review.pt-BR.png) |

### Threads: uma conversa com um agente

Uma thread é uma conversa com um agente num projeto. Ela trabalha na pasta do projeto, na branch que você escolher, ou numa worktree nova que parte da main remota. Ao lado da conversa ficam os arquivos do projeto (com as mudanças marcadas e a diferença a um clique), o Git com commit, o pull request com seus checks e um terminal.

| Conta, modelo e nível de raciocínio, por thread ou por etapa | Quanto resta de cada assinatura |
| --- | --- |
| ![O seletor de modelo](docs/images/picker.pt-BR.png) | ![Uso das assinaturas, nas últimas 5 horas e na semana](docs/images/usage.pt-BR.png) |

![A mesma thread no tema escuro, com a aba Git](docs/images/dark.pt-BR.png)

## Destaques

- Claude Code e Codex, pelos programas oficiais, com o seu login ou chave de API.
- Várias contas por provedor, com apelido, cor, plano, e-mail e quantos agentes cada uma pode rodar ao mesmo tempo.
- Modelo por etapa com conta reserva, e fila por conta que espera o limite de uso voltar.
- Permissão por thread ou tarefa: acesso total, edita sem perguntar, pergunta antes de editar ou só conversa. O "Modo automático" num pedido de permissão encerra as perguntas na hora.
- Worktree por tarefa, a partir da main remota por padrão, removida quando o PR é mesclado e nada se perderia.
- Arquivos, Git, pull request e terminal ao lado de cada conversa. Painéis laterais redimensionáveis e recolhíveis.
- Atualização do Claude Code e do Codex, e da lista de modelos, de dentro do app.
- Notificações do sistema quando um plano fica pronto, um PR é aberto, uma permissão é pedida ou uma tarefa falha.
- Inglês e português do Brasil. Tema claro, escuro ou igual ao sistema.

## Segurança

- **Confiança antes de tudo.** Abrir um projeto pede confirmação, porque os programas dos agentes podem rodar hooks e servidores MCP que vêm com o repositório. Nenhum agente começa num projeto em que você não confiou.
- **Agentes nunca fazem push.** Um pedido de push ou de uso do `gh` sempre chega até você, e nas etapas do quadro que rodam em sandbox o próprio Git recusa o push. Searching e Planning não conseguem alterar arquivos. Depois de cada etapa o Apex confere que a branch principal não foi mexida.
- **Chaves ficam no chaveiro.** As chaves de API ficam só no chaveiro do sistema (Secret Service, Keychain, Credential Manager), nunca no banco de dados, nos logs ou nas exportações. Os logins por assinatura ficam na pasta de cada programa oficial; o Apex não os lê nem copia.
- **Janela fechada.** O navegador embutido carrega só as páginas do próprio app, não abre janelas novas, tem uma Content Security Policy rígida e só pode chamar os comandos permitidos. Links abrem no seu navegador.
- **Sem telemetria.**

## Estado

Desenvolvimento inicial, versão 0.1. O Linux é o primeiro alvo; os caminhos de Windows e macOS existem no código, mas ainda não foram testados. Ainda não há versões publicadas: compile a partir do código, como abaixo.

## Instalar a partir do código (Ubuntu ou Debian)

Pacotes do sistema (Ubuntu 24.04 ou mais novo, Debian 13; exigem WebKitGTK 4.1):

```sh
sudo apt update
sudo apt install -y build-essential curl wget file git pkg-config \
  libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
  librsvg2-dev libssl-dev libxdo-dev patchelf
```

Rust (estável; a edição 2024 pede uma versão recente) e Node com pnpm pelo corepack:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"
# Node 22 ou mais novo: https://nodejs.org ou o seu gerenciador de versões
corepack enable
pnpm -C apps/desktop install
```

Rodar em desenvolvimento e compilar:

```sh
pnpm -C apps/desktop tauri dev                 # recarrega ao editar
pnpm -C apps/desktop tauri build --no-bundle   # só o binário: target/release/apex-app
pnpm -C apps/desktop tauri build --bundles deb # .deb em target/release/bundle/deb
```

O AppImage (`--bundles appimage`) baixa as ferramentas na primeira compilação, então precisa de rede.

Ao rodar, o app procura os programas oficiais `claude`, `codex`, `git` e `gh`. Instale os que for usar e faça o login neles como de costume. Os dados ficam em `~/.apex` (use `APEX_HOME` para mudar, por exemplo em testes). O registro do app fica em `~/.apex/logs/app`.

## Testes e verificações

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm -C apps/desktop check      # tipos, lint, testes da interface
```

Os testes nunca chamam um provedor de verdade nem a rede: usam o agente falso de `crates/fake-agent` e gravações de exemplo.

## Estrutura

- `crates/core`: toda a lógica e o estado (motor, SQLite, Git, agentes, terminais). Nunca depende do Tauri nem de crate de interface.
- `crates/cli`: executável sem tela sobre o `core`, para desenvolvimento e testes de ponta a ponta.
- `crates/fake-agent`: substituto dos programas oficiais nos testes.
- `apps/desktop`: interface React (`src`) e a casca Tauri (`src-tauri`). A interface só mostra o estado e envia comandos. A casca cuida da janela, da bandeja, das notificações, do registro e de um comando fino por método do motor.
- `docs`: documentos de manutenção (`docs/releasing.md`).

## Contribuir

Veja [CONTRIBUTING.md](CONTRIBUTING.md). Versão em inglês: [README.md](README.md).

## Licença

[Apache 2.0](LICENSE).
