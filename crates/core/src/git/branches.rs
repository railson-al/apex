//! The branches of a project folder, for choosing where a new thread works, and switching.

use std::path::{Path, PathBuf};

use super::{
    LONG, Opts, WRITE, current_branch_name, default_branch, git_read, git_run, git_try, has_origin,
    head_commit, is_repo, local_branch_exists, root,
};
use crate::error::{Error, Result};
use crate::model::{Branch, Branches};

/// Branches per list. More than this is cut, with a flag, so a repository with thousands of
/// remote branches costs no more to open than a small one.
const MAX_BRANCHES: usize = 200;

/// A branch name git accepts and no option can be made of.
pub(crate) async fn check_name(dir: &Path, name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && !name.starts_with('-')
        && git_try(dir, &["check-ref-format", &format!("refs/heads/{name}")])
            .await?
            .success();
    if valid {
        Ok(())
    } else {
        Err(Error::Invalid(format!("{name:?} is not a branch name")))
    }
}

/// One `for-each-ref` over `pattern`, most recent commit first, at most `MAX_BRANCHES + 1`
/// rows. Each row is the ref name without `prefix` and the worktree that has it checked out.
/// Ref names cannot hold a control character, so a TAB or a NUL is a safe separator.
async fn refs(dir: &Path, pattern: &str, prefix: &str) -> Result<Vec<(String, Option<PathBuf>)>> {
    let count = format!("--count={}", MAX_BRANCHES + 1);
    let out = git_read(
        dir,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            &count,
            "--format=%(refname)%00%(worktreepath)",
            pattern,
        ],
    )
    .await?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text
        .lines()
        .filter_map(|line| {
            let (name, path) = line.split_once('\0')?;
            let name = name.strip_prefix(prefix)?;
            Some((
                name.to_owned(),
                (!path.is_empty()).then(|| PathBuf::from(path)),
            ))
        })
        .collect())
}

fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// What the new-thread bar needs, from the repository alone: nothing here touches the
/// network. A folder that is not a repository, or has no commit yet, says so instead of
/// failing.
pub async fn list_branches(dir: &Path) -> Result<Branches> {
    if !is_repo(dir).await {
        return Ok(Branches {
            is_repo: false,
            has_commits: false,
            current: None,
            detached: false,
            default: None,
            has_remote: false,
            local: Vec::new(),
            remote: Vec::new(),
            truncated: false,
        });
    }
    let top = root(dir).await?;
    let has_commits = head_commit(dir).await?.is_some();
    let current = current_branch_name(dir).await?;
    let (local, remote, has_remote, default) = tokio::join!(
        refs(dir, "refs/heads", "refs/heads/"),
        refs(dir, "refs/remotes/origin", "refs/remotes/origin/"),
        has_origin(dir),
        async {
            if has_commits {
                default_branch(dir).await.map(Some)
            } else {
                Ok(None)
            }
        },
    );
    let (local, remote, has_remote, default) = (local?, remote?, has_remote?, default?);
    let truncated = local.len() > MAX_BRANCHES || remote.len() > MAX_BRANCHES;
    let mut local: Vec<Branch> = local
        .into_iter()
        .take(MAX_BRANCHES)
        .map(|(name, path)| Branch {
            name,
            in_use: path.filter(|p| !same_folder(p, &top)),
        })
        .collect();
    // The checked-out branch is always listed, however old its last commit is.
    if has_commits
        && let Some(name) = &current
        && !local.iter().any(|b| &b.name == name)
    {
        local.insert(
            0,
            Branch {
                name: name.clone(),
                in_use: None,
            },
        );
    }
    let remote = remote
        .into_iter()
        .take(MAX_BRANCHES)
        .map(|(name, _)| name)
        .filter(|name| name != "HEAD")
        .collect();
    Ok(Branches {
        is_repo: true,
        has_commits,
        detached: has_commits && current.is_none(),
        current,
        default,
        has_remote,
        local,
        remote,
        truncated,
    })
}

/// Switches the project folder to `name`, the way `git switch` does: never forced, nothing
/// stashed, so git itself refuses when a change would be lost and its message is the error.
/// A branch that exists only on `origin` gets a local tracking branch, as git makes it.
/// The caller makes sure no agent is working in the folder.
pub async fn switch_branch(dir: &Path, name: &str) -> Result<()> {
    check_name(dir, name).await?;
    let top = root(dir).await?;
    if current_branch_name(&top).await?.as_deref() == Some(name) {
        return Ok(());
    }
    let opts = Opts {
        timeout: LONG,
        ..WRITE
    };
    // `--guess` is what turns `origin/<name>` into a tracking branch when there is no local
    // one; with a local branch of that name it is not used.
    let args: Vec<&str> = if local_branch_exists(&top, name).await {
        vec!["switch", name]
    } else {
        vec!["switch", "--guess", name]
    };
    git_run(&top, &args, opts).await?;
    Ok(())
}
