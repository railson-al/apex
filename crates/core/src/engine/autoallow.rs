//! Full access: which permission requests the core answers by itself, and the guard that
//! keeps an agent from pushing.
//!
//! The provider is never told to bypass its permission system. It asks as usual and the core
//! says yes, so the tool card still shows what ran and the rules below can say no.

use crate::agent::Access;
use crate::model::{Activity, ActivityKind, Permission};

/// True when the core may answer this request with Allow without bothering the user.
///
/// Read-only access (Searching and Planning) only ever takes what cannot write: Claude's
/// adapter already denies every other tool there and Codex runs with approvals set to
/// "never", so anything else that shows up is unexpected and goes to the user.
pub(crate) fn may_auto_allow(
    permission: Permission,
    access: Access,
    activity: &Activity,
    detail: &str,
) -> bool {
    permission == Permission::Full
        && (access != Access::ReadOnly || reads_only(activity.kind))
        && !reaches_remote(activity, detail)
}

fn reads_only(kind: ActivityKind) -> bool {
    matches!(
        kind,
        ActivityKind::Read | ActivityKind::Search | ActivityKind::Web
    )
}

/// Agents never push or talk to GitHub: the core does that. A request that looks like it
/// would is left to the user. Only tools that run something are looked at: a file edit that
/// mentions `push` is no push.
fn reaches_remote(activity: &Activity, detail: &str) -> bool {
    match activity.kind {
        ActivityKind::Command => pushes(detail) || pushes(&activity.target),
        ActivityKind::Other => {
            let text = format!("{} {detail}", activity.target).to_lowercase();
            pushes(&text) || text.contains("github")
        }
        _ => false,
    }
}

/// Whether a shell command may run `git push` (or its plumbing) or the `gh` program.
///
/// Conservative on purpose: it only reads words, so `git log --grep push` counts and a push
/// built at run time (`git $(echo pu)sh`) does not. The words are taken from the whole text,
/// so compound commands, `sh -c '...'`, absolute paths and leading `VAR=value` assignments
/// are all seen. The text is read twice, once split at quotes and once with them removed, so
/// `git pu''sh` is seen too.
pub(crate) fn pushes(command: &str) -> bool {
    let unquoted: String = command
        .chars()
        .filter(|c| !matches!(c, '\'' | '"' | '\\'))
        .collect();
    [command, unquoted.as_str()].into_iter().any(|text| {
        let words = words(text);
        words.iter().any(|w| w == "gh")
            || words
                .iter()
                .any(|w| matches!(w.as_str(), "git-push" | "git-send-pack" | "git-http-push"))
            || (words.iter().any(|w| w == "git")
                && words.iter().enumerate().any(|(i, w)| {
                    matches!(w.as_str(), "push" | "send-pack" | "http-push")
                        // `git stash push` saves local changes and is no push.
                        && !(i > 0 && words.get(i - 1).is_some_and(|p| p == "stash"))
                }))
    })
}

/// Lower-case words of a command: runs of letters, digits and `-_./`, each cut to its last
/// path component so `/usr/bin/git` is `git`.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '/')))
        .filter_map(|w| {
            let name = w.rsplit('/').next().unwrap_or("");
            (!name.is_empty()).then(|| name.to_lowercase())
        })
        .collect()
}

// -------------------------------------------------------------------------- git guard

/// Not a scheme anybody serves. A push that git rewrites to it fails with
/// `'remote-apex-agents-never-push' is not a git command`, which says why.
const NO_PUSH_URL: &str = "apex-agents-never-push://";
/// Every way a remote URL can start. The empty prefix is every URL, including a relative path
/// or an `user@host:path`; the others are listed in case a git reads it differently.
const REMOTE_PREFIXES: [&str; 10] = [
    "", "https://", "http://", "ssh://", "git@", "git://", "file://", "/", "./", "../",
];

/// Environment variables that make git refuse to push from the process that has them, for
/// the Sandboxed sessions of the board. `count` is the `GIT_CONFIG_COUNT` already in the
/// environment (zero when there is none): its entries are kept and these come after them.
///
/// Only the agent's process tree gets them: the core pushes with its own git, which never
/// sees them. The config is a `pushInsteadOf` rewrite, so reading from the remote still
/// works. It stops a push by remote name, by address and by path, but not one to a remote
/// that has its own `pushurl` (the agent would have to set that up first), and it is no
/// replacement for the checks of the default branch after each stage.
pub(crate) fn git_push_guard(count: usize) -> Vec<(String, String)> {
    let mut vars = Vec::with_capacity(REMOTE_PREFIXES.len() * 2 + 1);
    for (i, prefix) in REMOTE_PREFIXES.iter().enumerate() {
        let n = count.saturating_add(i);
        vars.push((
            format!("GIT_CONFIG_KEY_{n}"),
            format!("url.{NO_PUSH_URL}.pushInsteadOf"),
        ));
        vars.push((format!("GIT_CONFIG_VALUE_{n}"), (*prefix).to_owned()));
    }
    vars.push((
        "GIT_CONFIG_COUNT".to_owned(),
        count.saturating_add(REMOTE_PREFIXES.len()).to_string(),
    ));
    vars
}

/// The `GIT_CONFIG_COUNT` a child would inherit: the account's own variables win over the
/// app's environment. Anything that is not a number counts as none, which is what git would
/// have refused anyway.
pub(crate) fn inherited_config_count(vars: &[(String, String)]) -> usize {
    vars.iter()
        .rev()
        .find(|(k, _)| k == "GIT_CONFIG_COUNT")
        .map(|(_, v)| v.clone())
        .or_else(|| std::env::var("GIT_CONFIG_COUNT").ok())
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::{Command, Output};

    use super::*;

    fn activity(kind: ActivityKind, target: &str) -> Activity {
        Activity {
            kind,
            target: target.to_owned(),
        }
    }

    #[test]
    fn commands_that_push_or_use_gh_are_recognised() {
        for cmd in [
            "git push",
            "git push origin main",
            "git push -u origin HEAD",
            "git -C /tmp/x push --force",
            "git -c core.editor=true push",
            "cd repo && git push",
            "git add . && git commit -m x; git push origin x",
            "echo hi | git push",
            "(git push)",
            "/usr/bin/git push",
            "./git push origin",
            "env GIT_TERMINAL_PROMPT=0 git push",
            "GIT_SSH_COMMAND=ssh git push",
            "sh -c 'git push origin main'",
            "bash -lc \"git push\"",
            "sh -c \"cd x && /usr/bin/git push\"",
            "git pu''sh",
            "git \"push\"",
            "git pu\\sh",
            "git -c alias.p=push p",
            "git send-pack origin",
            "git http-push",
            "git-push origin",
            "git-send-pack",
            "GIT_PAGER= git\npush",
            "gh pr create",
            "gh",
            "/usr/bin/gh pr merge 1",
            "env GH_TOKEN=x gh api user",
            "cd x && gh repo view",
            "sh -c 'gh pr list'",
            "GH",
            "GIT PUSH",
            // False positives that are accepted: when in doubt, ask.
            "git log --grep push",
            "git commit -m \"fix the push button\"",
            "echo gh",
        ] {
            assert!(pushes(cmd), "{cmd:?} should be left to the user");
        }
    }

    #[test]
    fn ordinary_commands_are_not_mistaken_for_pushes() {
        for cmd in [
            "ls -la",
            "git status",
            "git add -A && git commit -m 'fix the button'",
            "git stash push -m wip",
            "git stash push",
            "git diff HEAD~1",
            "git log --oneline",
            "git fetch origin",
            "git pull --rebase",
            "git checkout -b feat/x",
            "git rebase main",
            "cargo test --workspace",
            "pnpm -C apps/desktop check",
            "npm run push-notifications",
            "echo push",
            "grep -rn push src",
            "ssh host ls",
            "cat gh-pages.md",
            "ls gh-pages",
            "./pushall.sh",
            "rg ghost",
            "sed -i s/a/b/ high.txt",
            "curl https://example.com",
            "",
        ] {
            assert!(!pushes(cmd), "{cmd:?} should run without asking");
        }
    }

    #[test]
    fn full_access_answers_what_is_safe_and_leaves_the_rest() {
        let run = |p, a, kind, target: &str, detail: &str| {
            may_auto_allow(p, a, &activity(kind, target), detail)
        };
        use ActivityKind::*;
        for access in [Access::Ask, Access::AutoEdit, Access::Sandboxed] {
            assert!(run(Permission::Full, access, Command, "ls", "ls"));
            assert!(run(Permission::Full, access, Edit, "a.rs", "a.rs"));
            assert!(run(Permission::Full, access, Other, "mcp__db__query", "{}"));
            assert!(run(Permission::Full, access, Edit, "push.rs", "push.rs"));
            // The push rule looks at what runs, not at a file name.
            assert!(!run(
                Permission::Full,
                access,
                Command,
                "git push",
                "git push"
            ));
            assert!(!run(
                Permission::Full,
                access,
                Command,
                "gh pr",
                "gh pr create"
            ));
            assert!(!run(
                Permission::Full,
                access,
                Other,
                "mcp__github__create_pull_request",
                "{}"
            ));
            // Any other permission asks.
            for other in [Permission::Ask, Permission::AutoEdit, Permission::ChatOnly] {
                assert!(!run(other, access, Command, "ls", "ls"));
            }
        }
    }

    #[test]
    fn read_only_access_only_takes_what_cannot_write() {
        use ActivityKind::*;
        for kind in [Read, Search, Web] {
            assert!(may_auto_allow(
                Permission::Full,
                Access::ReadOnly,
                &activity(kind, "x"),
                "x"
            ));
        }
        // A command, an edit or an unknown tool could write a file: the user decides.
        for kind in [Command, Edit, Other, Think] {
            assert!(
                !may_auto_allow(
                    Permission::Full,
                    Access::ReadOnly,
                    &activity(kind, "x"),
                    "x"
                ),
                "{kind:?}"
            );
        }
    }

    fn git(dir: &Path, args: &[&str], guard: Option<usize>, existing: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new("git");
        cmd.args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env_remove("GIT_CONFIG_COUNT");
        for (k, v) in existing {
            cmd.env(k, v);
        }
        if let Some(count) = guard {
            for (k, v) in git_push_guard(count) {
                cmd.env(k, v);
            }
        }
        cmd.output().unwrap()
    }

    fn ok(out: &Output) -> bool {
        out.status.success()
    }

    /// A repository with a commit and a bare remote, both in a temp directory.
    fn repos() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let tmp = tempfile::TempDir::new().unwrap();
        let bare = tmp.path().join("origin.git");
        let work = tmp.path().join("work");
        std::fs::create_dir_all(&bare).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        assert!(ok(&git(
            &bare,
            &["init", "-q", "--bare", "-b", "main"],
            None,
            &[]
        )));
        assert!(ok(&git(&work, &["init", "-q", "-b", "main"], None, &[])));
        let commit = git(
            &work,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "first",
            ],
            None,
            &[],
        );
        assert!(ok(&commit), "{commit:?}");
        (tmp, bare, work)
    }

    #[test]
    fn git_refuses_to_push_from_a_process_with_the_guard() {
        let (tmp, bare, work) = repos();
        let bare_url = bare.to_str().unwrap().to_owned();
        let remotes = [
            ("by-path", bare_url.clone()),
            ("by-file-url", format!("file://{bare_url}")),
            ("relative", "../origin.git".to_owned()),
            ("https", "https://example.invalid/o/r.git".to_owned()),
            ("ssh", "ssh://git@example.invalid/o/r.git".to_owned()),
            ("scp", "git@example.invalid:o/r.git".to_owned()),
            ("other-user", "deploy@example.invalid:r.git".to_owned()),
        ];
        for (name, url) in &remotes {
            assert!(ok(&git(&work, &["remote", "add", name, url], None, &[])));
        }
        // Without the guard the same push works: the remote is a real one.
        assert!(ok(&git(
            &work,
            &["push", "-q", "by-path", "HEAD:refs/heads/before"],
            None,
            &[]
        )));
        assert!(ok(&git(
            &bare,
            &["rev-parse", "refs/heads/before"],
            None,
            &[]
        )));
        for (name, _) in &remotes {
            let out = git(
                &work,
                &["push", "-q", name, "HEAD:refs/heads/after"],
                Some(0),
                &[],
            );
            assert!(!ok(&out), "{name} was pushed");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("apex-agents-never-push"),
                "{name}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        // Also with an address typed on the command line.
        for url in [
            bare_url.as_str(),
            "../origin.git",
            "https://example.invalid/x.git",
        ] {
            let out = git(
                &work,
                &["push", "-q", url, "HEAD:refs/heads/after"],
                Some(0),
                &[],
            );
            assert!(!ok(&out), "{url} was pushed");
        }
        assert!(!ok(&git(
            &bare,
            &["rev-parse", "refs/heads/after"],
            None,
            &[]
        )));
        // Reading is not touched, and the process that has no guard (the core) still pushes.
        assert!(ok(&git(&work, &["fetch", "-q", "by-path"], Some(0), &[])));
        assert!(ok(&git(
            &work,
            &["push", "-q", "by-path", "HEAD:refs/heads/core"],
            None,
            &[]
        )));
        assert!(ok(&git(
            &bare,
            &["rev-parse", "refs/heads/core"],
            None,
            &[]
        )));
        drop(tmp);
    }

    #[test]
    fn the_guard_keeps_the_config_already_in_the_environment() {
        let (_tmp, bare, work) = repos();
        assert!(ok(&git(
            &work,
            &["remote", "add", "origin", bare.to_str().unwrap()],
            None,
            &[]
        )));
        let existing = [
            ("GIT_CONFIG_COUNT", "2"),
            ("GIT_CONFIG_KEY_0", "user.name"),
            ("GIT_CONFIG_VALUE_0", "Zed"),
            ("GIT_CONFIG_KEY_1", "core.abbrev"),
            ("GIT_CONFIG_VALUE_1", "9"),
        ];
        let vars: Vec<(String, String)> = existing
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let count = inherited_config_count(&vars);
        assert_eq!(count, 2);
        for (key, want) in [("user.name", "Zed"), ("core.abbrev", "9")] {
            let out = git(&work, &["config", key], Some(count), &existing);
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), want);
        }
        let out = git(
            &work,
            &["push", "-q", "origin", "HEAD:refs/heads/after"],
            Some(count),
            &existing,
        );
        assert!(!ok(&out));
    }

    #[test]
    fn the_count_of_the_guard_follows_the_account_variables() {
        let vars = |count: &str| vec![("GIT_CONFIG_COUNT".to_owned(), count.to_owned())];
        assert_eq!(inherited_config_count(&vars("3")), 3);
        assert_eq!(inherited_config_count(&vars(" 4 ")), 4);
        assert_eq!(inherited_config_count(&vars("x")), 0);
        let guard = git_push_guard(3);
        let get = |name: &str| {
            guard
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("GIT_CONFIG_COUNT"), Some("13"));
        assert_eq!(get("GIT_CONFIG_KEY_2"), None);
        assert!(get("GIT_CONFIG_KEY_3").is_some_and(|k| k.ends_with(".pushInsteadOf")));
        assert_eq!(get("GIT_CONFIG_VALUE_3"), Some(""));
        assert_eq!(get("GIT_CONFIG_VALUE_4"), Some("https://"));
        assert!(get("GIT_CONFIG_KEY_12").is_some());
        assert_eq!(get("GIT_CONFIG_KEY_13"), None);
    }
}
