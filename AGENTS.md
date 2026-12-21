# AGENTS.md

Apex is an open source desktop app (Linux, Windows, macOS) that runs coding agents such as Claude Code and Codex in threads and on a staged board. Low memory and CPU use is a core feature, not a nice-to-have.

## Layout

- `crates/core`: all logic and state. Never depends on `tauri` or any UI crate.
- `crates/cli`: headless binary over `core`, used for development and end-to-end tests.
- `apps/desktop`: Tauri shell and React UI. Only renders state and sends commands.

If a change puts a decision in the UI or a UI type in `core`, it is in the wrong place.

## Commands

Run before saying a change is done:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm -C apps/desktop check   # only if the UI changed: types, lint, tests
```

Run one test: `cargo test -p <crate> <test_name>`. Run the app: `pnpm -C apps/desktop tauri dev`.

## Rust

- No `unwrap`, `expect`, `panic!` or indexing that can fail outside tests. Return typed errors with `thiserror` in `core`; use `anyhow` only in `cli`.
- No `unsafe`. If it is truly needed, stop and ask.
- Make invalid states impossible: enums over booleans and strings, newtypes for ids.
- Never block the async runtime. File, Git and SQLite work goes through `spawn_blocking` or a dedicated thread.
- Never hold a lock across `.await`. Every channel is bounded.
- Every spawned task has an owner that can cancel it. No detached `tokio::spawn`.
- Keep OS-specific code in `core::platform`. No `cfg(target_os)` anywhere else.
- Borrow before cloning, but prefer clear code over clever lifetimes.

## Rules that protect users

- Run the official agent binaries unmodified. Never read, copy or log their credentials.
- API keys live only in the OS keychain: never in SQLite, logs, errors, `Debug` output or fixtures.
- Build processes with argument lists, never shell strings. Stopping an agent must kill its whole process tree.
- Save an event to SQLite before sending it to the UI.
- Searching and Planning stages are read-only. Agents never push to the default branch.
- Agent output is untrusted. An unknown event type is logged by name and skipped, never a crash.
- Released SQL migrations are never edited. Add a new one.

## Performance

- Nothing polls. Use OS events or wait on the process.
- Send agent output to the UI in 100 ms batches. Virtualize long lists and diffs.
- A new dependency needs a reason in the PR. Check first whether `std` or an existing crate covers it.

## Tests

- A bug fix starts with a test that fails. New behavior ships with its test.
- Tests never call a real provider or the network. Use the fake agent binary and recorded fixtures.
- Test Git code against real repositories in a temp directory, not mocks.
- No `sleep` in tests. Wait for the event, or use paused Tokio time.
- Never weaken, skip or delete a test to make it pass. If the test is wrong, say why.

## Workflow

- One concern per PR. No drive-by refactors or reformatting.
- Branch from `main`. Conventional Commits: `feat(core): queue tasks per account`.
- User-visible change: add a line under `Unreleased` in `CHANGELOG.md`.
- UI text goes in the locale files, in English and Brazilian Portuguese.
- Code, comments, commits and docs are in English. Comments explain why, not what.
- Do not push, tag, publish or change CI secrets unless asked.
- Preparing a release: follow `docs/releasing.md`.

When a request conflicts with these rules, or you could not run a check, say so instead of working around it.
