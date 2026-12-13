# Asaf — ADE desktop para agentes de código

> **English summary.** Asaf is a desktop environment for coding agents. It runs your locally authenticated Claude Code, Codex, Gemini CLI and OpenCode from one interface: projects and git worktrees on the left, agent chat threads in the center, git, PRs, files and an editor on the right. A Rust daemon (asafd) holds all the logic: SQLite storage, git/gh integration, adapters that parse each agent CLI's streamed JSON, and per-OS IPC over JSON-RPC 2.0 (Unix socket on Linux, named pipe on Windows). The UI is Tauri 2 + React + TypeScript and only renders. Asaf never stores credentials. Status: Linux MVP; Windows untested; macOS (SwiftUI) planned. Quick start: `make setup && make install && make dev`.

Use suas assinaturas locais do **Claude Code, Codex, Gemini CLI e OpenCode** numa única interface:
projetos e worktrees à esquerda, threads de chat com agentes no centro, git/PRs/arquivos/editor à direita.

## Arquitetura

```
┌──────────── UI (por plataforma) ────────────┐
│ Linux/Windows: Tauri 2 + React (apps/desktop)│   macOS (futuro): SwiftUI (apps/macos)
└───────────────┬──────────────────────────────┘
                │ JSON-RPC 2.0, NDJSON
                │ Unix socket ($XDG_RUNTIME_DIR/asaf/asafd.sock) | named pipe (\\.\pipe\asafd)
┌───────────────▼──────────────────────────────┐
│ asafd (daemon)                                │
│  asaf-core     SQLite: projetos, threads, uso │
│  asaf-git      git/gh CLI, worktrees, arquivos│
│  asaf-agents   adapters das CLIs (stream JSON)│
│  asaf-platform paths/IPC/PATH por SO          │
│  asaf-protocol contrato compartilhado         │
└───────────────────────────────────────────────┘
```

- Toda a lógica fica no daemon; as UIs só renderizam. Uma UI SwiftUI fala o mesmo protocolo
  (`crates/asaf-protocol` + `apps/desktop/src/lib/protocol.ts` como referência).
- Os agentes rodam as CLIs já autenticadas do usuário (`claude -p --output-format stream-json`,
  `codex exec --json`, `gemini --output-format stream-json`, `opencode run --format json`).
  O Asaf **não armazena credenciais**; só verifica a existência dos arquivos de login
  (respeitando `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `XDG_DATA_HOME`).
- "Uso" = tokens/custo reportados pelas CLIs nos turnos feitos pelo Asaf.
- Acesso a arquivos/git é restrito a diretórios de projetos registrados (sem `..`, sem symlink para fora).

## Desenvolvimento (Linux)

Requisitos: Rust stable, Node 20+, `git`, `gh` (opcional, para PRs), `webkit2gtk-4.1` + deps do Tauri.

```bash
make setup         # confere as dependências (Rust, Node, webkit2gtk, agentes)
make install       # dependências da UI
make dev           # abre o app com hot reload (inicia o asafd sozinho)
make dev-sandbox   # idem, com banco/socket isolados em /tmp/asaf-dev
make check         # formatação + clippy + typecheck + todos os testes
make bundle        # pacotes .deb/.AppImage
```

`make help` lista todos os alvos. Use `PROFILE=release` para compilar otimizado.

Variáveis: `ASAF_SOCKET` (endpoint IPC), `ASAF_DATA_DIR` (banco), `ASAFD_BIN` (binário do daemon), `RUST_LOG`.

## Portabilidade

| Plataforma | UI | IPC | Status |
|---|---|---|---|
| Linux | Tauri | Unix socket | MVP |
| Windows | Tauri | named pipe (`cfg(windows)` já implementado) | não testado |
| macOS | SwiftUI | Unix socket | planejado — ver `apps/macos/README.md` |
