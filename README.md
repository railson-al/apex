# Apex

Apex is an open source desktop app (Linux, Windows, macOS) that runs coding agents such as Claude Code and Codex in conversation threads and on a staged board (Searching, Planning, Implementation, Review). Low memory and CPU use is a core feature: the engine is Rust, and when you close the window while agents work, the app drops the webview and keeps only the engine behind a tray icon.

Status: early development, version 0.1. Linux is the first target. The Windows and macOS code paths exist but are not tested yet. There are no releases.

License: [Apache 2.0](LICENSE).

## Build and run on a clean Ubuntu or Debian machine

System packages (Ubuntu 24.04 and later, Debian 13; they need WebKitGTK 4.1):

```sh
sudo apt update
sudo apt install -y build-essential curl wget file git pkg-config \
  libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
  librsvg2-dev libssl-dev libxdo-dev patchelf
```

Rust (stable, edition 2024 needs a recent toolchain) and Node with pnpm through corepack:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
. "$HOME/.cargo/env"
# Node 22 or later: https://nodejs.org or your version manager
corepack enable
pnpm -C apps/desktop install
```

Run the app in development and build it:

```sh
pnpm -C apps/desktop tauri dev            # hot reload
pnpm -C apps/desktop tauri build --no-bundle   # just the binary: target/release/apex-app
pnpm -C apps/desktop tauri build --bundles deb # .deb under target/release/bundle/deb
```

The AppImage bundle (`--bundles appimage`) downloads its tools on the first build, so it needs network access.

At runtime the app looks for the official `claude`, `codex`, `git` and `gh` programs. Install the ones you use and sign in to them as usual. Data lives in `~/.apex` (set `APEX_HOME` to move it, for example for tests). The app log is in `~/.apex/logs/app`.

## Tests and checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm -C apps/desktop check      # types, lint, UI tests
```

Tests never call a real provider or the network: they use the fake agent in `crates/fake-agent` and recorded fixtures.

## Layout

- `crates/core`: all logic and state (engine, SQLite, Git, agents, terminals). Never depends on Tauri or any UI crate.
- `crates/cli`: headless binary over `core`, for development and end-to-end tests.
- `crates/fake-agent`: stand-in for the official agent programs in tests.
- `apps/desktop`: React UI (`src`) and the Tauri shell (`src-tauri`). The UI only renders state and sends commands. The shell owns the window, the tray, notifications, logging and a thin command per engine method.
- `docs`: maintainer docs (`docs/releasing.md`).

## Security notes

- Trust: opening a new project asks for confirmation, because the agent programs may run hooks and MCP servers that come with the repository. No agent starts in a project you did not trust.
- Agent permissions: the default is full access: the app answers the agent's permission requests itself, so it stops for you only to approve a plan and at the end, with the PR. A request to push or to use `gh` still comes to you. You can pick another default in Settings, change it per thread or task, or press "Automatic mode" on a permission card. "Edit without asking" is per thread and never a default. Searching and Planning are read-only. Agents never push to the default branch; only `apex/` branches are pushed.
- Keychain: API keys live only in the OS keychain (Secret Service, Keychain, Credential Manager), never in the database, logs or exports. Subscription logins stay in each official program's own folder; Apex does not read or copy them. Without a keychain on Linux the key is kept in memory until the app exits.
- Window: the embedded browser loads only the app's own pages, opens no new windows, has a strict Content Security Policy and may call only the allowed commands. Links open in your browser.
- Telemetry: none.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Portuguese version: [README.pt-BR.md](README.pt-BR.md).
