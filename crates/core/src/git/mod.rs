//! Git through the installed `git` program, and GitHub through `gh`.
//!
//! Every command is an argument list, never a shell string. Paths always come after
//! `--` and are literal (no globbing), and reads never run external diff or textconv
//! programs. Output is `-z` wherever git offers it, so odd file names survive.

mod branches;
mod gh;
mod guard;
mod worktree;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::Notify;

use crate::error::{Error, Result};
use crate::model::{ChangeKind, ChangedFile, DiffLine, DiffLineKind, FileDiff, GitStatus};
use crate::platform::{self, ProcessTree};

pub use branches::{list_branches, switch_branch};
pub(crate) use gh::parse_time;
pub use gh::{create_pr, merge_pr, pr_file_diff, pr_head_sha, view_pr};
pub use guard::{BranchRefs, RefMove, TreeChange, TreeState, branch_refs, tree_state};
pub use worktree::{RemoveOutcome, Worktree, create, dir_size, discard, fetch_base, push, remove};

const LOCAL: Duration = Duration::from_secs(60);
/// Commits run hooks and pushes cross the network.
const LONG: Duration = Duration::from_secs(600);
const MAX_OUT: usize = 16 * 1024 * 1024;
const MAX_ERR: usize = 64 * 1024;
const MAX_DIFF_LINES: usize = 5000;
const MAX_LINE_CHARS: usize = 2000;
/// Untracked files are counted by reading them, so only so many are, and only so much of each.
const MAX_COUNTED_UNTRACKED: usize = 1000;
const MAX_COUNTED_BYTES: usize = 1024 * 1024;
const BRANCH_PREFIX: &str = "apex/";

#[derive(Clone, Copy)]
pub(crate) enum Tool {
    Git,
    Gh,
}

impl Tool {
    fn error(self, message: String) -> Error {
        match self {
            Self::Git => Error::Git { message },
            Self::Gh => Error::Gh { message },
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Opts<'a> {
    pub read_only: bool,
    pub stdin: Option<&'a [u8]>,
    pub timeout: Duration,
    pub max_out: usize,
    pub env: &'a [(&'a str, &'a str)],
}

const READ: Opts<'static> = Opts {
    read_only: true,
    stdin: None,
    timeout: LOCAL,
    max_out: MAX_OUT,
    env: &[],
};
const WRITE: Opts<'static> = Opts {
    read_only: false,
    ..READ
};

pub(crate) struct Output {
    /// None when a signal ended the process.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Stdout hit `max_out` and the process was stopped.
    pub cut: bool,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == Some(0) && !self.cut
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
}

/// Runs a program in `dir` and waits for it, killing its whole process tree on
/// timeout. A non-zero exit is not an error here.
pub(crate) async fn exec(
    tool: Tool,
    program: &Path,
    dir: &Path,
    args: &[&str],
    opts: Opts<'_>,
    env: &[(&str, &str)],
) -> Result<Output> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .env("PATH", platform::child_path().await)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .stdin(if opts.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if opts.read_only {
        cmd.env("GIT_OPTIONAL_LOCKS", "0");
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut tree = ProcessTree::spawn(&mut cmd)
        .map_err(|e| tool.error(format!("could not start {}: {e}", program.display())))?;
    let stdin = tree.child.stdin.take();
    let (stdout, stderr) = match (tree.child.stdout.take(), tree.child.stderr.take()) {
        (Some(o), Some(e)) => (o, e),
        _ => return Err(tool.error("no output pipes".into())),
    };
    let stop = Notify::new();
    let io = async {
        let write = async {
            if let (Some(mut pipe), Some(data)) = (stdin, opts.stdin) {
                // A program that exits early closes the pipe: its exit code says why.
                let _ = pipe.write_all(data).await;
            }
        };
        let out = async {
            let (buf, cut) = read_capped(stdout, opts.max_out).await;
            if cut {
                stop.notify_one();
            }
            (buf, cut)
        };
        let err = async {
            tokio::select! {
                (buf, _) = read_capped(stderr, MAX_ERR) => buf,
                () = stop.notified() => Vec::new(),
            }
        };
        let (_, (stdout, cut), stderr) = tokio::join!(write, out, err);
        (stdout, stderr, cut)
    };
    let Ok((stdout, stderr, cut)) = tokio::time::timeout(opts.timeout, io).await else {
        tree.kill_tree(Duration::from_millis(200)).await.ok();
        return Err(tool.error(format!(
            "{} timed out after {} s",
            program.display(),
            opts.timeout.as_secs()
        )));
    };
    let status = if cut {
        tree.kill_tree(Duration::from_millis(200)).await
    } else {
        tree.wait().await
    }
    .map_err(|e| tool.error(e.to_string()))?;
    Ok(Output {
        code: status.code(),
        stdout,
        stderr,
        cut,
    })
}

/// Reads up to `max` bytes. The flag says there was more.
pub(crate) async fn read_capped(mut pipe: impl AsyncRead + Unpin, max: usize) -> (Vec<u8>, bool) {
    let mut buf = Vec::new();
    let mut chunk = vec![0u8; 16 * 1024];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => return (buf, false),
            Ok(n) => {
                let room = max.saturating_sub(buf.len());
                buf.extend(chunk.iter().take(n.min(room)));
                if n > room {
                    return (buf, true);
                }
            }
        }
    }
}

/// Removes `user:password@` from URLs and trims, so an error can be shown to the user.
pub(crate) fn scrub(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '\'' | '"'))
            .unwrap_or(tail.len());
        let (authority, after) = tail.split_at(end);
        out.push_str(
            authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host),
        );
        rest = after;
    }
    out.push_str(rest);
    out.trim().chars().take(2000).collect()
}

fn failure(tool: Tool, out: &Output, what: &str) -> Error {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let text = if stderr.trim().is_empty() {
        String::from_utf8_lossy(&out.stdout)
    } else {
        stderr
    };
    let text = scrub(&text);
    tool.error(match (text.is_empty(), out.code) {
        (false, _) => text,
        (true, Some(code)) => format!("{what} failed with exit code {code}"),
        (true, None) => format!("{what} was stopped"),
    })
}

async fn program() -> Result<PathBuf> {
    platform::find_program("git", None)
        .await
        .map_err(|_| Error::Git {
            message: "git is not installed".into(),
        })
}

pub(crate) async fn git_with(dir: &Path, args: &[&str], opts: Opts<'_>) -> Result<Output> {
    exec(Tool::Git, &program().await?, dir, args, opts, opts.env).await
}

/// Read-only git; a non-zero exit comes back in the output.
pub(crate) async fn git_try(dir: &Path, args: &[&str]) -> Result<Output> {
    git_with(dir, args, READ).await
}

/// Read-only git; a non-zero exit is an error.
async fn git_read(dir: &Path, args: &[&str]) -> Result<Output> {
    let out = git_try(dir, args).await?;
    if out.success() {
        Ok(out)
    } else {
        Err(failure(
            Tool::Git,
            &out,
            args.first().copied().unwrap_or("git"),
        ))
    }
}

/// Git that may write; a non-zero exit is an error.
pub(crate) async fn git_write(dir: &Path, args: &[&str]) -> Result<Output> {
    git_run(dir, args, WRITE).await
}

pub(crate) async fn git_run(dir: &Path, args: &[&str], opts: Opts<'_>) -> Result<Output> {
    let out = git_with(dir, args, opts).await?;
    if out.success() {
        Ok(out)
    } else {
        Err(failure(
            Tool::Git,
            &out,
            args.first().copied().unwrap_or("git"),
        ))
    }
}

pub(crate) fn utf8(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| Error::Invalid(format!("path is not valid UTF-8: {}", path.display())))
}

fn one_line(out: &Output) -> String {
    out.text().trim_end_matches(['\n', '\r']).to_owned()
}

// ------------------------------------------------------------------ repository

pub async fn is_repo(path: &Path) -> bool {
    git_try(path, &["rev-parse", "--is-inside-work-tree"])
        .await
        .is_ok_and(|o| o.success() && o.text().trim() == "true")
}

/// The top folder of the working tree that holds `path`.
pub async fn root(path: &Path) -> Result<PathBuf> {
    let out = git_read(path, &["rev-parse", "--show-toplevel"]).await?;
    Ok(PathBuf::from(one_line(&out)))
}

/// The checked-out branch, or None on a detached head (and in a repository with no commit,
/// where the branch has a name but nothing in it yet: that name is returned).
pub(crate) async fn current_branch_name(dir: &Path) -> Result<Option<String>> {
    let out = git_try(dir, &["symbolic-ref", "--short", "-q", "HEAD"]).await?;
    Ok(out.success().then(|| one_line(&out)))
}

/// The branch, or the short hash on a detached head.
pub async fn current_branch(dir: &Path) -> Result<String> {
    let out = git_try(dir, &["symbolic-ref", "--short", "-q", "HEAD"]).await?;
    if out.success() {
        return Ok(one_line(&out));
    }
    let out = git_read(dir, &["rev-parse", "--short", "HEAD"]).await?;
    Ok(one_line(&out))
}

async fn local_branch_exists(dir: &Path, branch: &str) -> bool {
    let name = format!("refs/heads/{branch}");
    git_try(dir, &["show-ref", "--verify", "--quiet", &name])
        .await
        .is_ok_and(|o| o.success())
}

/// `origin/HEAD` when the clone has it, else `init.defaultBranch`, `main` or `master`,
/// whichever exists locally. A repository with no branch yet gives its current name.
pub async fn default_branch(dir: &Path) -> Result<String> {
    let origin = git_try(
        dir,
        &["symbolic-ref", "--short", "-q", "refs/remotes/origin/HEAD"],
    )
    .await?;
    if origin.success() {
        let text = one_line(&origin);
        if let Some(name) = text.strip_prefix("origin/") {
            return Ok(name.to_owned());
        }
    }
    let configured = git_try(dir, &["config", "--get", "init.defaultBranch"]).await?;
    let configured = one_line(&configured);
    let candidates = [configured.as_str(), "main", "master"];
    for name in candidates.iter().filter(|n| !n.is_empty()) {
        if local_branch_exists(dir, name).await {
            return Ok((*name).to_owned());
        }
    }
    current_branch(dir).await
}

pub async fn has_remote(dir: &Path) -> Result<bool> {
    let out = git_read(dir, &["remote"]).await?;
    Ok(!out.text().trim().is_empty())
}

/// The remote the core fetches from and pushes to is called `origin`.
pub async fn has_origin(dir: &Path) -> Result<bool> {
    let out = git_read(dir, &["remote"]).await?;
    Ok(out.text().lines().any(|l| l.trim() == "origin"))
}

pub(crate) async fn ref_exists(dir: &Path, name: &str) -> bool {
    git_try(dir, &["show-ref", "--verify", "--quiet", name])
        .await
        .is_ok_and(|o| o.success())
}

/// What a worktree's commits are counted from: the recorded base while its ref exists, else
/// the local default branch (a worktree made before the base was recorded, or a ref that
/// is gone). Always a full ref when there is one.
pub async fn compare_ref(dir: &Path, base: Option<&crate::model::BaseRef>) -> Result<String> {
    if let Some(base) = base {
        let name = base.git_ref();
        if ref_exists(dir, &name).await {
            return Ok(name);
        }
    }
    let default = default_branch(dir).await?;
    let local = format!("refs/heads/{default}");
    Ok(if ref_exists(dir, &local).await {
        local
    } else {
        default
    })
}

/// The commit the branch of `dir` (HEAD) forked from `base_ref`, if there is one.
pub async fn merge_base(dir: &Path, base_ref: &str) -> Result<Option<String>> {
    let out = git_try(dir, &["merge-base", "HEAD", base_ref]).await?;
    let hash = one_line(&out);
    Ok((out.success() && !hash.is_empty()).then_some(hash))
}

/// Commits on HEAD that `base_ref` does not have.
pub async fn commits_ahead(dir: &Path, base_ref: &str) -> Result<u64> {
    let range = format!("{base_ref}..HEAD");
    let out = git_try(dir, &["rev-list", "--count", &range]).await?;
    out.text().trim().parse().map_err(|_| Error::Git {
        message: "could not count the commits of the branch".into(),
    })
}

/// The full hash of HEAD, or None in a repository without a commit.
pub async fn head_commit(dir: &Path) -> Result<Option<String>> {
    let out = git_try(dir, &["rev-parse", "--verify", "-q", "HEAD"]).await?;
    Ok(out.success().then(|| one_line(&out)))
}

// ---------------------------------------------------------------------- status

struct Entry {
    x: u8,
    y: u8,
    path: String,
}

fn utf8_or_warn(bytes: &[u8]) -> Option<String> {
    match std::str::from_utf8(bytes) {
        Ok(s) => Some(s.to_owned()),
        Err(_) => {
            tracing::warn!("skipping a path that is not valid UTF-8");
            None
        }
    }
}

/// `status --porcelain=v1 -z`: `XY path\0`, and `orig\0` after it for renames and copies.
fn parse_status(raw: &[u8]) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut tokens = raw.split(|b| *b == 0).filter(|t| !t.is_empty());
    while let Some(token) = tokens.next() {
        let Some((xy, path)) = token.split_at_checked(3) else {
            continue;
        };
        let (Some(&x), Some(&y)) = (xy.first(), xy.get(1)) else {
            continue;
        };
        if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
            tokens.next();
        }
        if let Some(path) = utf8_or_warn(path) {
            entries.push(Entry { x, y, path });
        }
    }
    entries
}

fn change_kind(x: u8, y: u8) -> ChangeKind {
    if x == b'?' {
        ChangeKind::Added
    } else if x == b'R' || y == b'R' {
        ChangeKind::Renamed
    } else if x == b'D' || y == b'D' {
        ChangeKind::Deleted
    } else if x == b'A' || y == b'A' {
        ChangeKind::Added
    } else {
        ChangeKind::Modified
    }
}

/// `diff --numstat -z`: `added\tremoved\tpath\0`, or `added\tremoved\t\0old\0new\0` for renames.
/// Binary files show `-`, which counts as 0. Keys are the new path.
fn parse_numstat(raw: &[u8]) -> HashMap<String, (u32, u32)> {
    let mut counts = HashMap::new();
    let mut tokens = raw.split(|b| *b == 0);
    while let Some(token) = tokens.next() {
        let mut parts = token.splitn(3, |b| *b == b'\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let number = |b: &[u8]| {
            std::str::from_utf8(b)
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0)
        };
        let path = if path.is_empty() {
            tokens.next();
            tokens.next().unwrap_or_default()
        } else {
            path
        };
        if let Some(path) = utf8_or_warn(path) {
            counts.insert(path, (number(added), number(removed)));
        }
    }
    counts
}

/// Lines in a new file, read from the start only. Binary and unreadable files count 0.
fn count_lines(path: &Path) -> u32 {
    use std::io::Read;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_symlink() {
        return 1;
    }
    if !meta.is_file() {
        return 0;
    }
    let mut buf = Vec::new();
    let Ok(file) = std::fs::File::open(path) else {
        return 0;
    };
    if file
        .take(MAX_COUNTED_BYTES as u64)
        .read_to_end(&mut buf)
        .is_err()
    {
        return 0;
    }
    if buf.iter().take(8000).any(|b| *b == 0) {
        return 0;
    }
    let newlines = buf.iter().filter(|b| **b == b'\n').count();
    let open_line = usize::from(buf.last().is_some_and(|b| *b != b'\n'));
    u32::try_from(newlines + open_line).unwrap_or(u32::MAX)
}

/// Branch and changed files against HEAD, staged and not, with line counts.
/// `dir` is any folder of the working tree. A repository without commits works.
pub async fn status(dir: &Path) -> Result<GitStatus> {
    let unborn = head_commit(dir).await?.is_none();
    let base = if unborn { "--cached" } else { "HEAD" };
    let numstat_args = [
        "diff",
        "--numstat",
        "-z",
        "-M",
        "--no-ext-diff",
        "--no-textconv",
        base,
    ];
    let (branch, root, porcelain, numstat) = tokio::join!(
        current_branch(dir),
        root(dir),
        git_read(
            dir,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"]
        ),
        git_read(dir, &numstat_args),
    );
    let (branch, root) = (branch?, root?);
    let entries = parse_status(&porcelain?.stdout);
    let counts = parse_numstat(&numstat?.stdout);
    let untracked: Vec<String> = entries
        .iter()
        .filter(|e| e.x == b'?')
        .take(MAX_COUNTED_UNTRACKED)
        .map(|e| e.path.clone())
        .collect();
    let lines = tokio::task::spawn_blocking(move || {
        untracked
            .into_iter()
            .map(|p| {
                let n = count_lines(&root.join(&p));
                (p, n)
            })
            .collect::<HashMap<_, _>>()
    })
    .await
    .map_err(|e| Error::Invalid(e.to_string()))?;
    let files = entries
        .into_iter()
        .map(|e| {
            let (added, removed) = if e.x == b'?' {
                (lines.get(&e.path).copied().unwrap_or(0), 0)
            } else {
                counts.get(&e.path).copied().unwrap_or((0, 0))
            };
            ChangedFile {
                change: change_kind(e.x, e.y),
                path: e.path,
                added,
                removed,
            }
        })
        .collect();
    Ok(GitStatus { branch, files })
}

// ------------------------------------------------------------------------ diff

fn parse_patch(raw: &[u8], path: &str, cut: bool) -> FileDiff {
    let text = String::from_utf8_lossy(raw);
    let mut diff = FileDiff {
        path: path.to_owned(),
        binary: false,
        lines: Vec::new(),
        truncated: cut,
    };
    let mut in_hunk = false;
    for line in text.lines() {
        if !in_hunk && line.starts_with("Binary files ") {
            diff.binary = true;
            break;
        }
        let kind = match line.as_bytes().first() {
            Some(b'@') if line.starts_with("@@") => {
                in_hunk = true;
                DiffLineKind::Hunk
            }
            _ if !in_hunk => continue,
            Some(b'+') => DiffLineKind::Added,
            Some(b'-') => DiffLineKind::Removed,
            Some(b' ') => DiffLineKind::Context,
            // "\ No newline at end of file" and anything else.
            _ => continue,
        };
        if diff.lines.len() >= MAX_DIFF_LINES {
            diff.truncated = true;
            break;
        }
        let text = match line.char_indices().nth(MAX_LINE_CHARS) {
            Some((end, _)) => line.get(..end).unwrap_or(line),
            None => line,
        };
        diff.lines.push(DiffLine {
            kind,
            text: text.to_owned(),
        });
    }
    diff
}

/// The old name when `range` renames something to `path`.
async fn rename_source(dir: &Path, range: &[&str], path: &str) -> Result<Option<String>> {
    let mut args = vec!["diff", "--name-status", "-z", "-M", "--no-ext-diff"];
    args.extend(range);
    let out = git_read(dir, &args).await?;
    let mut tokens = out.stdout.split(|b| *b == 0);
    while let Some(status) = tokens.next() {
        if status.is_empty() {
            continue;
        }
        let two = matches!(status.first(), Some(b'R' | b'C'));
        let first = tokens.next().unwrap_or_default();
        if two {
            let second = tokens.next().unwrap_or_default();
            if second == path.as_bytes() {
                return Ok(utf8_or_warn(first));
            }
        }
    }
    Ok(None)
}

/// Patch of one file between the sides named by `range` (`HEAD`, `--cached`, `a...b`).
pub(crate) async fn patch(dir: &Path, range: &[&str], path: &str) -> Result<FileDiff> {
    let old = rename_source(dir, range, path).await?;
    let mut args = vec!["diff", "-M", "--no-ext-diff", "--no-textconv"];
    args.extend(range);
    args.extend(["--", path]);
    args.extend(old.as_deref());
    let out = git_read(dir, &args).await?;
    Ok(parse_patch(&out.stdout, path, out.cut))
}

/// What changed in one file since HEAD. Untracked files show as all added.
pub async fn diff(dir: &Path, path: &str) -> Result<FileDiff> {
    if path.is_empty() {
        return Err(Error::Invalid("empty path".into()));
    }
    let untracked = git_read(
        dir,
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            path,
        ],
    )
    .await?;
    if !untracked.stdout.is_empty() {
        // Exit code 1 means "there are differences".
        let out = git_try(
            dir,
            &[
                "diff",
                "--no-index",
                "--no-ext-diff",
                "--no-textconv",
                "--",
                "/dev/null",
                path,
            ],
        )
        .await?;
        if !matches!(out.code, Some(0 | 1)) {
            return Err(failure(Tool::Git, &out, "diff"));
        }
        return Ok(parse_patch(&out.stdout, path, out.cut));
    }
    let base = if head_commit(dir).await?.is_none() {
        "--cached"
    } else {
        "HEAD"
    };
    patch(dir, &[base], path).await
}

// ---------------------------------------------------------------------- commit

/// Removes `index.lock` of the worktree at `dir`, which a git that was killed while it
/// wrote the index leaves behind and which makes every later add or commit fail. Only for a
/// caller that knows no git of its own is running there: the core runs one git write at a
/// time per task, and calls this right after it killed one. True when a lock was removed.
pub async fn clear_stale_index_lock(dir: &Path) -> Result<bool> {
    let out = git_read(dir, &["rev-parse", "--git-path", "index.lock"]).await?;
    let lock = dir.join(one_line(&out));
    match tokio::fs::remove_file(&lock).await {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitOutcome {
    Committed { hash: String },
    NothingToCommit,
}

/// Stages everything and commits it. Hooks and signing run as the user configured.
pub async fn commit_all(dir: &Path, message: &str) -> Result<CommitOutcome> {
    if message.trim().is_empty() {
        return Err(Error::Invalid("empty commit message".into()));
    }
    git_write(dir, &["add", "-A"]).await?;
    let staged = git_try(dir, &["diff", "--cached", "--quiet", "--exit-code"]).await?;
    match staged.code {
        Some(0) => return Ok(CommitOutcome::NothingToCommit),
        Some(1) => {}
        _ => return Err(failure(Tool::Git, &staged, "diff")),
    }
    let opts = Opts {
        stdin: Some(message.as_bytes()),
        timeout: LONG,
        ..WRITE
    };
    git_run(dir, &["commit", "-F", "-"], opts).await?;
    let hash = git_read(dir, &["rev-parse", "--short", "HEAD"]).await?;
    Ok(CommitOutcome::Committed {
        hash: one_line(&hash),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_removes_credentials_from_urls() {
        let text =
            "fatal: unable to access 'https://user:ghp_secret@github.com/a/b.git/': denied\n";
        let clean = scrub(text);
        assert!(!clean.contains("ghp_secret"), "{clean}");
        assert!(clean.contains("https://github.com/a/b.git/"), "{clean}");
        assert_eq!(scrub("ssh://git@host/x"), "ssh://host/x");
        assert_eq!(scrub("no url here"), "no url here");
    }

    #[test]
    fn status_tokens_with_renames() {
        let raw = b"R  new name.txt\0old.txt\0?? -dash\0 M a\nb\0";
        let entries = parse_status(raw);
        let paths: Vec<_> = entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["new name.txt", "-dash", "a\nb"]);
        assert_eq!(change_kind(entries[0].x, entries[0].y), ChangeKind::Renamed);
    }

    #[test]
    fn numstat_with_rename_and_binary() {
        let raw = b"3\t1\ta b.txt\0-\t-\tbin.png\x002\t0\t\0old\0new\0";
        let counts = parse_numstat(raw);
        assert_eq!(counts["a b.txt"], (3, 1));
        assert_eq!(counts["bin.png"], (0, 0));
        assert_eq!(counts["new"], (2, 0));
    }

    #[test]
    fn patch_is_cut_and_binary_is_flagged() {
        let mut raw = String::from("diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n");
        raw.push_str(&"+line\n".repeat(MAX_DIFF_LINES + 10));
        let diff = parse_patch(raw.as_bytes(), "x", false);
        assert!(diff.truncated);
        assert_eq!(diff.lines.len(), MAX_DIFF_LINES);
        let bin = parse_patch(
            b"diff --git a/x b/x\nBinary files a/x and b/x differ\n",
            "x",
            false,
        );
        assert!(bin.binary && bin.lines.is_empty());
        let long = format!("@@ -1 +1 @@\n+{}\n", "é".repeat(MAX_LINE_CHARS * 2));
        let diff = parse_patch(long.as_bytes(), "x", false);
        assert_eq!(diff.lines[1].text.chars().count(), MAX_LINE_CHARS);
    }
}
