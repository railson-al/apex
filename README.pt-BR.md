# Apex

O Apex é um aplicativo de código aberto (Linux, Windows, macOS) que roda agentes de código, como Claude Code e Codex, em threads de conversa e em um quadro por etapas (Searching, Planning, Implementation, Review). Gastar pouca memória e pouco processador é uma característica central: o motor é em Rust e, ao fechar a janela com agentes trabalhando, o app descarta o navegador embutido e deixa só o motor vivo, atrás de um ícone na bandeja.

Estado: desenvolvimento inicial, versão 0.1. O Linux é o primeiro alvo. Os caminhos de Windows e macOS existem no código, mas ainda não foram testados. Ainda não há versões publicadas.

Licença: [Apache 2.0](LICENSE).

## Compilar e rodar em uma máquina Ubuntu ou Debian limpa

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

## Segurança

- Confiança: abrir um projeto novo pede confirmação, porque os programas dos agentes podem executar hooks e servidores MCP que vêm no repositório. Nenhum agente começa em projeto que você não confiou.
- Permissões do agente: o padrão é acesso total: o app responde sozinho aos pedidos de permissão do agente e só para para você aprovar o plano e no fim, com o PR. Um pedido de push ou de uso do `gh` continua vindo para você. Dá para trocar o padrão nas configurações, mudar por thread ou tarefa, ou apertar "Modo automático" no cartão de permissão. "Edita sem perguntar" vale por thread e nunca vira padrão. Searching e Planning só leem. Agentes nunca fazem push na branch principal; só branches `apex/` são enviadas.
- Cofre: chaves de API ficam só no cofre do sistema (Secret Service, Keychain, Gerenciador de Credenciais), nunca no banco, nos registros nem na exportação. O login das assinaturas fica na pasta de cada programa oficial; o Apex não lê nem copia. Sem cofre no Linux, a chave fica na memória até o app fechar.
- Janela: o navegador embutido carrega só as páginas do próprio app, não abre janelas novas, tem uma Política de Segurança de Conteúdo estrita e só chama os comandos liberados. Links abrem no seu navegador.
- Telemetria: nenhuma.

## Contribuir

Veja [CONTRIBUTING.md](CONTRIBUTING.md). Versão em inglês: [README.md](README.md).
