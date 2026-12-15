//! Publicação restrita à worktree e branch registradas para a task.
use crate::{current_branch, git, list_worktrees, validate_ref, GitError, Result};
use std::path::Path;

pub fn validate_worktree(repo: &Path, wt: &Path, branch: &str, base: &str) -> Result<()> {
    validate_ref(branch)?;
    validate_ref(base)?;
    if branch == base || !branch.starts_with("apex/task-") {
        return Err(GitError::Parse(
            "branch de publicação não pertence a uma task".into(),
        ));
    }
    let canonical = wt.canonicalize()?;
    if repo.canonicalize()? == canonical {
        return Err(GitError::Parse(
            "não é permitido publicar pela raiz do projeto".into(),
        ));
    }
    let registered = list_worktrees(repo)?.into_iter().any(|w| {
        !w.is_main
            && w.branch.as_deref() == Some(branch)
            && Path::new(&w.path).canonicalize().ok().as_ref() == Some(&canonical)
    });
    if !registered || current_branch(wt)?.as_deref() != Some(branch) {
        return Err(GitError::Parse(
            "worktree não está na branch esperada da task".into(),
        ));
    }
    Ok(())
}

pub fn commit_changes(wt: &Path, message: &str) -> Result<(String, bool)> {
    if !git(wt, &["diff", "--name-only", "--diff-filter=U"])?
        .trim()
        .is_empty()
    {
        return Err(GitError::Parse(
            "worktree contém conflitos não resolvidos".into(),
        ));
    }
    crate::ensure_info_exclude(wt, ".apex/")?;
    git(wt, &["add", "-A", "--", "."])?;
    let staged = git(wt, &["diff", "--cached", "--name-only", "-z"])?;
    if staged
        .split('\0')
        .any(|p| p == ".apex" || p.starts_with(".apex/"))
    {
        return Err(GitError::Parse(
            "anexos .apex não podem fazer parte do commit".into(),
        ));
    }
    let created = !staged.is_empty();
    if created {
        git(wt, &["commit", "-m", message])?;
    }
    if !git(wt, &["status", "--porcelain"])?.trim().is_empty() {
        return Err(GitError::Parse(
            "a worktree mudou durante o commit; revise antes de publicar".into(),
        ));
    }
    Ok((git(wt, &["rev-parse", "HEAD"])?.trim().into(), created))
}

pub fn has_changes(wt: &Path, base: &str) -> Result<bool> {
    validate_ref(base)?;
    let remote = format!("origin/{base}");
    let base = if crate::remote_branch_exists(wt, &remote) {
        remote.as_str()
    } else {
        base
    };
    Ok(
        !git(wt, &["diff", "--name-only", &format!("{base}...HEAD")])?
            .trim()
            .is_empty(),
    )
}

pub fn push(wt: &Path, branch: &str) -> Result<()> {
    validate_ref(branch)?;
    git(
        wt,
        &[
            "push",
            "--set-upstream",
            "origin",
            &format!("HEAD:refs/heads/{branch}"),
        ],
    )
    .map(|_| ())
}

/// Chamado apenas após merge confirmado; -D permite também merges por squash.
pub fn cleanup(repo: &Path, wt: &Path, branch: &str, base: &str, merged_head: &str) -> Result<()> {
    validate_ref(branch)?;
    if branch == base || !branch.starts_with("apex/task-") {
        return Err(GitError::Parse("branch não pertence a uma task".into()));
    }
    if merged_head.is_empty() {
        return Err(GitError::Parse("head do PR não informado".into()));
    }
    if wt.exists() {
        validate_worktree(repo, wt, branch, base)?;
        if !git(wt, &["status", "--porcelain"])?.trim().is_empty() {
            return Err(GitError::Parse(
                "worktree com alterações locais; limpeza preservou os arquivos".into(),
            ));
        }
        if git(wt, &["rev-parse", "HEAD"])?.trim() != merged_head {
            return Err(GitError::Parse(
                "worktree tem commits diferentes do PR; limpeza preservada".into(),
            ));
        }
        crate::remove_worktree(repo, wt, false)?;
    }
    if crate::branch_exists(repo, branch) {
        if git(repo, &["rev-parse", &format!("refs/heads/{branch}")])?.trim() != merged_head {
            return Err(GitError::Parse(
                "branch local mudou; limpeza preservada".into(),
            ));
        }
        git(repo, &["branch", "-D", "--", branch])?;
    }
    Ok(())
}
