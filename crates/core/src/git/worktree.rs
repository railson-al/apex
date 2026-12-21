//! One worktree and one `apex/` branch per task, outside the project folder.

use std::path::{Component, Path, PathBuf};

use super::{
    BRANCH_PREFIX, LONG, Opts, WRITE, default_branch, git_run, git_try, git_write,
    local_branch_exists, root, utf8,
};
use crate::error::{Error, Result};
use crate::model::ThreadId;

const MAX_SLUG: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveOutcome {
    Removed {
        branch_deleted: bool,
    },
    /// Uncommitted, untracked or ignored files (a `.env`, a log) that removing the folder
    /// would lose: nothing was touched. Whole ignored folders (`node_modules/`, `target/`)
    /// are build output that can be made again and do not count.
    Dirty,
}

/// Lowercase ASCII words joined by `-`. Portuguese accents lose their mark.
fn slugify(text: &str, max: usize) -> String {
    let mut slug = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        let c = match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            c => c,
        };
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    slug.truncate(max);
    slug.trim_end_matches('-').to_owned()
}

/// A new branch `apex/<slug>` from the local default branch, checked out at
/// `data_dir/worktrees/<project>/<slug>`. A taken name gets `-2`, `-3`...
pub async fn create(
    repo: &Path,
    data_dir: &Path,
    title: &str,
    thread: &ThreadId,
) -> Result<Worktree> {
    let top = root(repo).await?;
    let default = default_branch(&top).await?;
    if !local_branch_exists(&top, &default).await {
        return Err(Error::Git {
            message: format!("the default branch {default} does not exist here yet"),
        });
    }
    let project = top
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| slugify(n, MAX_SLUG))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "project".into());
    let parent = data_dir.join("worktrees").join(project);
    tokio::fs::create_dir_all(&parent).await?;
    let slug = match slugify(title, MAX_SLUG) {
        s if s.is_empty() => format!("task-{}", thread.0.chars().take(8).collect::<String>()),
        s => s,
    };
    let start = format!("refs/heads/{default}");
    for n in 1..=100 {
        let name = if n == 1 {
            slug.clone()
        } else {
            format!("{slug}-{n}")
        };
        let branch = format!("{BRANCH_PREFIX}{name}");
        let path = parent.join(&name);
        if local_branch_exists(&top, &branch).await || tokio::fs::try_exists(&path).await? {
            continue;
        }
        let path_arg = utf8(&path)?;
        git_write(
            &top,
            &[
                "worktree",
                "add",
                "--no-track",
                "-b",
                &branch,
                path_arg,
                &start,
            ],
        )
        .await?;
        return Ok(Worktree { path, branch });
    }
    Err(Error::Git {
        message: format!("no free branch name for {slug}"),
    })
}

/// True when `path` is strictly inside `base`, after resolving links where it exists.
fn inside(base: &Path, path: &Path) -> bool {
    let Ok(base) = base.canonicalize() else {
        return false;
    };
    let resolved = match path.canonicalize() {
        Ok(p) => p,
        Err(_) if path.components().any(|c| c == Component::ParentDir) => return false,
        Err(_) => path.to_owned(),
    };
    resolved != base && resolved.starts_with(&base)
}

/// True when the `-z` output of `git status --porcelain --ignored=matching` lists
/// something a removal would lose. Git prints an ignored folder as one entry that ends
/// with `/` (the folder matched a pattern as a whole) and every other ignored file on its
/// own; any other kind of entry is a change. A rename's second field only follows an entry
/// that already counts.
fn would_lose_files(status: &[u8]) -> bool {
    status
        .split(|b| *b == 0)
        .any(|entry| match entry.strip_prefix(b"!! ") {
            Some(path) => !path.ends_with(b"/"),
            None => !entry.is_empty(),
        })
}

/// Takes a task's worktree away, never with force. Changes that are not committed, and
/// ignored files that are not part of a whole ignored folder, keep it in place (a `.env`
/// someone put there is lost with the folder; `node_modules/` or `target/` are not worth
/// keeping a worktree for). The local branch goes only when it is merged into the default
/// branch, or when the caller knows the PR was merged (a squash leaves the branch
/// unmerged as far as git can tell) and every commit on the branch is contained in
/// `pr_head` (the PR's head commit) or in `origin/<branch>`. Commits made after the
/// merge, which exist only here, keep the branch.
pub async fn remove(
    repo: &Path,
    data_dir: &Path,
    worktree: &Path,
    branch: &str,
    pr_merged: bool,
    pr_head: Option<&str>,
) -> Result<RemoveOutcome> {
    if !inside(&data_dir.join("worktrees"), worktree) {
        return Err(Error::Invalid(format!(
            "{} is not inside the worktrees folder",
            worktree.display()
        )));
    }
    if !branch.starts_with(BRANCH_PREFIX) {
        return Err(Error::Invalid(format!("{branch} is not an apex branch")));
    }
    let top = root(repo).await?;
    if tokio::fs::try_exists(worktree).await? {
        let dirty = git_try(
            worktree,
            &[
                "status",
                "--porcelain",
                "-z",
                "--untracked-files=all",
                "--ignored=matching",
            ],
        )
        .await?;
        if !dirty.success() || would_lose_files(&dirty.stdout) {
            return Ok(RemoveOutcome::Dirty);
        }
        git_write(&top, &["worktree", "remove", utf8(worktree)?]).await?;
    }
    git_write(&top, &["worktree", "prune"]).await?;
    let branch_deleted = delete_branch(&top, branch, pr_merged, pr_head).await?;
    Ok(RemoveOutcome::Removed { branch_deleted })
}

async fn is_ancestor(top: &Path, ancestor: &str, of: &str) -> Result<bool> {
    Ok(git_try(top, &["merge-base", "--is-ancestor", ancestor, of])
        .await?
        .success())
}

async fn delete_branch(
    top: &Path,
    branch: &str,
    pr_merged: bool,
    pr_head: Option<&str>,
) -> Result<bool> {
    if !local_branch_exists(top, branch).await {
        return Ok(false);
    }
    let local = format!("refs/heads/{branch}");
    let default = default_branch(top).await?;
    let mut safe = is_ancestor(top, &local, &format!("refs/heads/{default}")).await?;
    if !safe && pr_merged {
        // A missing remote ref (deleted and pruned) says nothing, so the branch stays.
        let remote = format!("refs/remotes/origin/{branch}");
        let pushed = local_ref_exists(top, &remote).await;
        safe = (pushed && is_ancestor(top, &local, &remote).await?)
            || match pr_head {
                Some(head) if !head.starts_with('-') => is_ancestor(top, &local, head).await?,
                _ => false,
            };
    }
    if safe {
        git_write(top, &["branch", "-D", branch]).await?;
    }
    Ok(safe)
}

async fn local_ref_exists(top: &Path, name: &str) -> bool {
    git_try(top, &["show-ref", "--verify", "--quiet", name])
        .await
        .is_ok_and(|o| o.success())
}

/// Bytes on disk under `path`, links not followed.
pub async fn dir_size(path: &Path) -> Result<u64> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut total = 0u64;
        let mut stack = vec![path];
        while let Some(dir) = stack.pop() {
            // A folder that vanished or cannot be read counts as empty.
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(meta) = entry.metadata() else { continue };
                if meta.is_dir() {
                    stack.push(entry.path());
                } else {
                    total = total.saturating_add(meta.len());
                }
            }
        }
        total
    })
    .await
    .map_err(|e| Error::Invalid(e.to_string()))
}

/// Nothing a push does may wait for a person: no prompt on the terminal and no
/// askpass window. Credential helpers (keychain, `gh auth git-credential`) still
/// run, since they do not prompt. ssh gets `BatchMode` unless the user chose a command.
fn no_prompt_env(user_ssh: bool) -> Vec<(&'static str, &'static str)> {
    let mut env = vec![
        ("GIT_ASKPASS", "false"),
        ("SSH_ASKPASS", "false"),
        ("SSH_ASKPASS_REQUIRE", "never"),
        ("GCM_INTERACTIVE", "never"),
    ];
    if !user_ssh {
        env.push(("GIT_SSH_COMMAND", "ssh -oBatchMode=yes"));
    }
    env
}

/// Pushes an `apex/` branch to `origin` with an explicit refspec, never forced.
/// The default branch and any other branch are refused here, not by the caller.
pub async fn push(worktree: &Path, branch: &str) -> Result<()> {
    let refuse = |why: &str| Error::PushRefused(format!("{branch}: {why}"));
    if !branch.starts_with(BRANCH_PREFIX) || branch.len() == BRANCH_PREFIX.len() {
        return Err(refuse("not an apex branch"));
    }
    let name = format!("refs/heads/{branch}");
    if !git_try(worktree, &["check-ref-format", &name])
        .await?
        .success()
    {
        return Err(refuse("not a valid branch name"));
    }
    if default_branch(worktree).await? == branch {
        return Err(refuse("it is the default branch"));
    }
    let configured = git_try(worktree, &["config", "--get", "core.sshCommand"]).await?;
    let user_ssh = std::env::var_os("GIT_SSH_COMMAND").is_some()
        || std::env::var_os("GIT_SSH").is_some()
        || !configured.stdout.is_empty();
    let env = no_prompt_env(user_ssh);
    let refspec = format!("{name}:{name}");
    let opts = Opts {
        timeout: LONG,
        env: &env,
        ..WRITE
    };
    git_run(
        worktree,
        &["push", "--set-upstream", "origin", &refspec],
        opts,
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_never_prompts_and_keeps_the_users_ssh_command() {
        let env = no_prompt_env(false);
        assert!(env.contains(&("GIT_SSH_COMMAND", "ssh -oBatchMode=yes")));
        assert!(env.contains(&("GIT_ASKPASS", "false")));
        assert!(env.contains(&("SSH_ASKPASS_REQUIRE", "never")));
        assert!(
            no_prompt_env(true)
                .iter()
                .all(|(k, _)| *k != "GIT_SSH_COMMAND")
        );
    }

    #[test]
    fn only_ignored_folders_do_not_count_as_lost_files() {
        assert!(!would_lose_files(b""));
        assert!(!would_lose_files(b"!! node_modules/\0!! target/\0"));
        assert!(would_lose_files(b"!! .env\0"));
        assert!(would_lose_files(b"!! target/\0!! docs/run.log\0"));
        assert!(would_lose_files(b"?? new.txt\0"));
        assert!(would_lose_files(b" M README.md\0"));
        assert!(would_lose_files(b"R  new\0old\0"));
        // A file named like an ignored folder is not one.
        assert!(would_lose_files(b"!! notes\0"));
    }

    #[test]
    fn slug_from_portuguese_title() {
        assert_eq!(
            slugify("Correção do botão de salvar — ÀÉÎÕÜ!", 40),
            "correcao-do-botao-de-salvar-aeiou"
        );
        assert_eq!(slugify("  --Olá,   mundo--  ", 40), "ola-mundo");
        assert_eq!(slugify("日本語", 40), "");
        let long = slugify(&"palavra ".repeat(20), MAX_SLUG);
        assert!(long.len() <= MAX_SLUG && !long.ends_with('-'));
    }
}
