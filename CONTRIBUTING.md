# Contributing

Read [AGENTS.md](AGENTS.md) first: it is the rule set for humans and coding agents alike.

- One concern per pull request. No drive-by refactors or reformatting.
- Branch from `main`. Use Conventional Commits, for example `feat(core): queue tasks per account`.
- A bug fix starts with a test that fails. New behavior ships with its test. Tests never use the network or a real provider.
- Before opening a PR run `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` and, if the UI changed, `pnpm -C apps/desktop check`.
- A user-visible change adds a line under `Unreleased` in `CHANGELOG.md`. UI text goes in the locale files, in English and Brazilian Portuguese.
- A new dependency needs a reason in the PR.
- Code, comments, commits and docs are in English. Releases follow [docs/releasing.md](docs/releasing.md).

License: [Apache 2.0](LICENSE).
