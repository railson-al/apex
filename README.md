# Apex

**Put Claude Code and Codex to work in parallel, and only step in when it matters.**

Apex is an open source desktop app that runs the official coding agents (Claude Code and Codex) on your own machine, with your own subscriptions. Talk to them in threads, or hand them tasks on a board where each task goes through research, a plan you approve, implementation and an independent review, and ends as a pull request.

![Apex: a thread with its files, the agent at work and the change it is making](docs/images/threads.png)

## Why Apex

- **Many agents, one place.** Several tasks run at once, each in its own Git worktree, so they never step on each other or on your checkout.
- **You decide, it does the rest.** With full access (the default) an agent asks you nothing while it works. It stops for you twice: to approve the plan, and at the end, with the pull request.
- **A second opinion on every change.** A Review stage, which can run on another model or provider, reads the change and sends it back when something is wrong. What it cannot check from its sandbox (your credentials, a real service, a browser) becomes a checklist in the PR instead of an endless loop.
- **Your subscriptions, your accounts.** Connect several Claude and Codex accounts, give each a nickname and a color, and see how much of each plan is used. Tasks queue per account and can fall back to a reserve account when one hits its limit.
- **Light on your machine.** The engine is written in Rust. Close the window while agents work and the app drops its web view and keeps only the engine, behind a tray icon.
- **Nothing hidden.** No telemetry. The agents are the official programs, unmodified. Keys stay in the OS keychain.

## How it works

### The board: from idea to pull request

Write what you need and put it in the queue. Apex takes it through four stages, with the model you pick for each one:

1. **Searching** reads the code and gathers what the task needs. Read only.
2. **Planning** writes the steps, the files and the tests. Read only. You approve the plan or ask for changes.
3. **Implementation** makes the change in the task's worktree and commits it.
4. **Review** checks the change and either approves it or sends it back to Implementation, with what to fix.

When the review approves, Apex pushes the task's `apex/` branch and opens the pull request with the plan, the summary and the review. Agents never push: Apex does, and never to your default branch.

![The board, with tasks in every stage](docs/images/board.png)

| Approve the plan before any code is written | When review keeps saying no, you decide |
| --- | --- |
| ![A plan waiting for approval](docs/images/plan.png) | ![A task stopped by review, with open points, manual checks and "Approve anyway"](docs/images/review.png) |

### Threads: a conversation with an agent

A thread is a chat with an agent in a project. It works in the project folder, on the branch you choose, or in a new worktree that starts from the remote main branch. Beside the conversation you have the project's files (with the changes marked and a diff one click away), Git with commit, the pull request with its checks, and a terminal.

| Account, model and reasoning level, per thread or per stage | How much of each subscription is left |
| --- | --- |
| ![The model picker](docs/images/picker.png) | ![Subscription usage, the last 5 hours and the week](docs/images/usage.png) |

![The same thread in the dark theme, with the Git tab](docs/images/dark.png)

## Highlights

- Claude Code and Codex, through their official programs and your own login or API key.
- Several accounts per provider, with nickname, color, plan, e-mail and how many agents each may run at once.
- Per-stage models with a reserve account, and a queue per account that waits for a usage limit to reset.
- Permissions per thread or task: full access, edit without asking, ask before editing, or chat only. "Automatic mode" on a permission card stops the questions at once.
- Worktree per task, from the remote main branch by default, removed when the PR is merged and nothing would be lost.
- Files, Git, pull request and terminal beside every conversation. Resizable and collapsible side panels.
- Updates of Claude Code and Codex, and of the model lists, from inside the app.
- System notifications when a plan is ready, a PR is open, a permission is needed or a task fails.
- English and Brazilian Portuguese. Light, dark or system theme.

## Safety

- **Trust first.** Opening a project asks for confirmation, because the agent programs may run hooks and MCP servers that come with a repository. No agent starts in a project you did not trust.
- **Agents never push.** A request to push or to use `gh` always comes to you, and in the board's sandboxed stages Git itself refuses to push. Searching and Planning cannot change files. After every stage Apex checks that the default branch was not touched.
- **Keys stay in the keychain.** API keys live only in the OS keychain (Secret Service, Keychain, Credential Manager), never in the database, logs or exports. Subscription logins stay in each official program's own folder; Apex does not read or copy them.
- **A locked-down window.** The embedded browser loads only the app's own pages, opens no new windows, has a strict Content Security Policy and may call only the allowed commands. Links open in your browser.
- **No telemetry.**

## Status

Early development, version 0.1. Linux is the first target; the Windows and macOS code paths exist but are not tested yet. There are no releases yet: build it from source as below.

## Install from source (Ubuntu or Debian)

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

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Leia em português: [README.pt-BR.md](README.pt-BR.md).

## License

[Apache 2.0](LICENSE).
