# Releasing

Pushing a `vX.Y.Z` tag starts the release workflow, which builds the installers and creates a **draft** GitHub release. A maintainer tests the draft and publishes it by hand.

## Version

- The only version number is `workspace.package.version` in the root `Cargo.toml`. Crates inherit it, and `tauri.conf.json` has no `version` field.
- Semantic Versioning. Before 1.0, a breaking change bumps the minor version and everything else bumps the patch.
- Pre-releases use `vX.Y.Z-beta.N` and are marked as pre-release on GitHub.

## Steps

1. Confirm CI is green on `main` for Linux, Windows and macOS.
2. On a `release/vX.Y.Z` branch, bump the version and run `cargo check --workspace` to update `Cargo.lock`.
3. In `CHANGELOG.md`, rename `Unreleased` to `X.Y.Z` with today's date and add a new empty `Unreleased`. Write for users, not from commit titles.
4. Open the PR `chore(release): vX.Y.Z` and wait for a maintainer to merge it.
5. Only when a maintainer asks, tag the merge commit:

   ```sh
   git switch main && git pull --ff-only
   git tag -a vX.Y.Z -m "vX.Y.Z"
   git push origin vX.Y.Z
   ```

6. Wait for every job in the release workflow. If one fails, do not publish a partial release.

## Before publishing the draft

- [ ] Installers present: `.deb` and AppImage, Windows `.exe`, macOS `.dmg` for Apple Silicon and Intel
- [ ] Windows and macOS installers are signed, and the macOS one is notarized
- [ ] Each installer opens on a clean machine
- [ ] Updating from the previous version keeps threads, tasks and settings
- [ ] Memory and CPU are within the project targets on all three systems
- [ ] Release notes match the changelog

## If something goes wrong

- Never move or reuse a tag that was pushed, and never replace a file in a published release.
- Bad release: mark it as pre-release so it stops being the latest, fix it on `main`, and ship the next patch version.
- Leaked secret: revoke it first, then clean up.
