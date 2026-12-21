//! Snapshots that tell what an agent changed behind the engine's back.
//!
//! The core never takes an agent's word for what it did not do: before and after a stage it
//! reads the refs of the default branch, and, for a stage that may only read, the state of
//! the task's tracked files. A snapshot only reports; undoing a change is the user's call.

use std::collections::BTreeMap;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::path::Path;

use super::{Entry, git_read, head_commit, parse_status, root};
use crate::error::{Error, Result};

/// How many file names a report spells out before it says "and N more".
const LISTED_FILES: usize = 10;

fn short(hash: &str) -> String {
    hash.chars().take(7).collect()
}

fn shown(hash: Option<&str>) -> String {
    hash.map_or_else(|| "nothing".to_owned(), short)
}

// ------------------------------------------------------------------ the branch

/// Where `refs/heads/<branch>` and `refs/remotes/origin/<branch>` point. None: no such ref.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchRefs {
    local: (String, Option<String>),
    remote: (String, Option<String>),
}

/// One ref that is not where it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefMove {
    pub name: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

impl fmt::Display for RefMove {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} went from {} to {}",
            self.name,
            shown(self.before.as_deref()),
            shown(self.after.as_deref())
        )
    }
}

/// One `for-each-ref` call. The names are matched exactly, so `main` never picks up
/// `main-2` or `main/x`.
pub async fn branch_refs(dir: &Path, branch: &str) -> Result<BranchRefs> {
    let local = format!("refs/heads/{branch}");
    let remote = format!("refs/remotes/origin/{branch}");
    let out = git_read(
        dir,
        &[
            "for-each-ref",
            "--format=%(objectname) %(refname)",
            &local,
            &remote,
        ],
    )
    .await?;
    let text = String::from_utf8_lossy(&out.stdout);
    let find = |name: &str| {
        text.lines()
            .filter_map(|line| line.split_once(' '))
            .find(|(_, refname)| *refname == name)
            .map(|(hash, _)| hash.to_owned())
    };
    Ok(BranchRefs {
        local: (local.clone(), find(&local)),
        remote: (remote.clone(), find(&remote)),
    })
}

impl BranchRefs {
    /// What moved between this snapshot (the earlier one) and `later`, created or deleted
    /// refs included. The remote-tracking ref counts only when `remote_too`: the core's own
    /// fetch moves it, and a caller that cannot rule one out leaves it out.
    pub fn moves_to(&self, later: &Self, remote_too: bool) -> Vec<RefMove> {
        let pairs = [(&self.local, &later.local), (&self.remote, &later.remote)];
        pairs
            .into_iter()
            .take(if remote_too { 2 } else { 1 })
            .filter(|(before, after)| before.1 != after.1)
            .map(|(before, after)| RefMove {
                name: before.0.clone(),
                before: before.1.clone(),
                after: after.1.clone(),
            })
            .collect()
    }
}

// ---------------------------------------------------------------- the worktree

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileState {
    /// Index and worktree columns of `status`.
    xy: (u8, u8),
    /// A hash of what the file holds now, so a file that was already modified and changes
    /// further is seen. None: gone, or not a file.
    content: Option<u64>,
}

/// HEAD and every tracked file that differs from it, staged or not. Untracked files are
/// not part of it: a test run is allowed to leave build output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeState {
    head: Option<String>,
    files: BTreeMap<String, FileState>,
}

/// What a read-only stage did to the code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeChange {
    pub head: Option<(Option<String>, Option<String>)>,
    /// Tracked files whose state is not what it was, sorted.
    pub files: Vec<String>,
}

impl TreeChange {
    pub fn is_empty(&self) -> bool {
        self.head.is_none() && self.files.is_empty()
    }
}

impl fmt::Display for TreeChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Vec::new();
        if let Some((before, after)) = &self.head {
            parts.push(format!(
                "HEAD went from {} to {}",
                shown(before.as_deref()),
                shown(after.as_deref())
            ));
        }
        if !self.files.is_empty() {
            let listed: Vec<&str> = self
                .files
                .iter()
                .take(LISTED_FILES)
                .map(String::as_str)
                .collect();
            let mut text = format!("changed tracked files: {}", listed.join(", "));
            let more = self.files.len().saturating_sub(LISTED_FILES);
            if more > 0 {
                text.push_str(&format!(" and {more} more"));
            }
            parts.push(text);
        }
        f.write_str(&parts.join("; "))
    }
}

/// A hash of the file's bytes (of the target, for a link). Read in chunks: a modified file
/// may be large.
fn content_hash(path: &Path) -> Option<u64> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let mut hasher = DefaultHasher::new();
    if meta.is_symlink() {
        std::fs::read_link(path).ok()?.hash(&mut hasher);
    } else if meta.is_file() {
        let mut file = std::fs::File::open(path).ok()?;
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => chunk.get(..n)?.hash(&mut hasher),
                Err(_) => return None,
            }
        }
    } else {
        return None;
    }
    Some(hasher.finish())
}

/// Reads the state of the tracked files of the worktree at `dir`.
pub async fn tree_state(dir: &Path) -> Result<TreeState> {
    let top = root(dir).await?;
    let (head, porcelain) = tokio::join!(
        head_commit(dir),
        git_read(
            dir,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=no",
                "--no-renames",
            ],
        ),
    );
    let (head, entries) = (head?, parse_status(&porcelain?.stdout));
    let files = tokio::task::spawn_blocking(move || {
        entries
            .into_iter()
            .map(|Entry { x, y, path }| {
                let content = content_hash(&top.join(&path));
                (
                    path,
                    FileState {
                        xy: (x, y),
                        content,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>()
    })
    .await
    .map_err(|e| Error::Invalid(e.to_string()))?;
    Ok(TreeState { head, files })
}

impl TreeState {
    /// No tracked file differs from HEAD, staged or not.
    pub fn is_clean(&self) -> bool {
        self.files.is_empty()
    }

    /// What changed between this snapshot (the earlier one) and `later`.
    pub fn changes_to(&self, later: &Self) -> TreeChange {
        let head = (self.head != later.head).then(|| (self.head.clone(), later.head.clone()));
        let mut files: Vec<String> = self
            .files
            .keys()
            .chain(later.files.keys())
            .filter(|path| self.files.get(*path) != later.files.get(*path))
            .cloned()
            .collect();
        files.sort();
        files.dedup();
        TreeChange { head, files }
    }
}
