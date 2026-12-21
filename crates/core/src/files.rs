//! The file tree of the open thread, and a signal when something in it changes.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use crate::error::{Error, Result};
use crate::git;
use crate::model::{ChangeKind, ChangedFile, DirEntry};

const MAX_ENTRIES: usize = 2000;
/// Reading a folder with more than this is cut before sorting, to bound memory.
const MAX_READ: usize = 20_000;
const DEBOUNCE: Duration = Duration::from_millis(300);
/// A steady stream of writes still gives a signal this often.
const MAX_WAIT: Duration = Duration::from_secs(2);
/// Folders nobody wants to watch when git cannot say what is ignored.
const HEAVY: [&str; 6] = [
    "node_modules",
    "target",
    "dist",
    ".venv",
    "__pycache__",
    ".next",
];

// ------------------------------------------------------------------- listing

/// A relative path with only plain names in it.
fn clean_rel(rel: &str) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for part in Path::new(rel).components() {
        match part {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return Err(Error::Invalid(format!("path leaves the project: {rel}"))),
        }
    }
    Ok(out)
}

/// One level of `root/rel`: folders first, then names ignoring case. `.git` is
/// hidden, files git reports as changed are marked, and so are the folders that
/// hold them. A link is listed as a file and never followed, and a `rel` that
/// reaches outside `root` through one is refused.
pub async fn list_dir(root: &Path, rel: &str, changes: &[ChangedFile]) -> Result<Vec<DirEntry>> {
    let rel = clean_rel(rel)?;
    let root = root.to_owned();
    let changes: Vec<(String, ChangeKind)> =
        changes.iter().map(|c| (c.path.clone(), c.change)).collect();
    tokio::task::spawn_blocking(move || list_blocking(&root, &rel, &changes))
        .await
        .map_err(|e| Error::Invalid(e.to_string()))?
}

fn list_blocking(
    root: &Path,
    rel: &Path,
    changes: &[(String, ChangeKind)],
) -> Result<Vec<DirEntry>> {
    let dir = root.join(rel).canonicalize()?;
    if !dir.starts_with(root.canonicalize()?) {
        return Err(Error::Invalid("path leaves the project".into()));
    }
    let files: HashMap<&str, ChangeKind> = changes.iter().map(|(p, k)| (p.as_str(), *k)).collect();
    let mut dirty_dirs: HashSet<&str> = HashSet::new();
    for (path, _) in changes {
        let mut end = path.len();
        while let Some(i) = path.get(..end).and_then(|p| p.rfind('/')) {
            dirty_dirs.insert(path.get(..i).unwrap_or_default());
            end = i;
        }
    }
    let prefix: Vec<String> = rel
        .components()
        .filter_map(|c| c.as_os_str().to_str().map(str::to_owned))
        .collect();
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(&dir)?.take(MAX_READ).flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            tracing::warn!(dir = %dir.display(), "skipping a name that is not valid UTF-8");
            continue;
        };
        if name == ".git" {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = prefix
            .iter()
            .chain([&name])
            .cloned()
            .collect::<Vec<_>>()
            .join("/");
        let is_dir = kind.is_dir();
        let change = if is_dir {
            dirty_dirs
                .contains(path.as_str())
                .then_some(ChangeKind::Modified)
        } else {
            files.get(path.as_str()).copied()
        };
        entries.push(DirEntry {
            name,
            path,
            is_dir,
            change,
        });
    }
    entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase(), e.name.clone()));
    entries.truncate(MAX_ENTRIES);
    Ok(entries)
}

// ------------------------------------------------------------------- watcher

/// Watches one project folder and says when something changed. Watching is
/// per folder, never recursive, and skips what git ignores, so the number of
/// inotify watches stays small. Dropping it stops everything.
pub struct Watcher {
    changed: mpsc::Receiver<()>,
    task: JoinHandle<()>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Watcher {
    /// A burst of changes gives one signal, a little after the burst ends. If the
    /// system limit on watches is reached the rest of the tree goes unwatched and
    /// a warning is logged.
    pub async fn start(root: &Path) -> Result<Self> {
        let ctx = Ctx::new(root).await;
        let (raw_tx, raw_rx) = mpsc::channel(512);
        let overflow = Arc::new(AtomicBool::new(false));
        let flag = overflow.clone();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            match res {
                Ok(event) => {
                    if raw_tx.try_send(event).is_err() {
                        flag.store(true, Ordering::Relaxed);
                    }
                }
                // Events were lost: the task rescans.
                Err(_) => flag.store(true, Ordering::Relaxed),
            }
        })
        .map_err(|e| Error::Invalid(format!("cannot watch files: {e}")))?;
        let mut limit_hit = false;
        for dir in ctx.dirs(None).await {
            add_watch(
                &mut watcher,
                &dir,
                RecursiveMode::NonRecursive,
                &mut limit_hit,
            );
        }
        if let Some(git_dir) = &ctx.git_dir {
            add_watch(
                &mut watcher,
                git_dir,
                RecursiveMode::NonRecursive,
                &mut limit_hit,
            );
        }
        if let Some(common) = &ctx.common_dir {
            add_watch(
                &mut watcher,
                &common.join("refs/heads"),
                RecursiveMode::Recursive,
                &mut limit_hit,
            );
        }
        let (tx, changed) = mpsc::channel(1);
        let task = tokio::spawn(run(Task {
            ctx,
            watcher,
            raw_rx,
            overflow,
            tx,
            limit_hit,
        }));
        Ok(Self { changed, task })
    }

    /// Waits for the next signal. False once watching has stopped.
    pub async fn changed(&mut self) -> bool {
        self.changed.recv().await.is_some()
    }
}

fn add_watch(
    watcher: &mut RecommendedWatcher,
    path: &Path,
    mode: RecursiveMode,
    limit_hit: &mut bool,
) {
    if *limit_hit {
        return;
    }
    match watcher.watch(path, mode) {
        Ok(()) => {}
        Err(e) if matches!(e.kind, notify::ErrorKind::MaxFilesWatch) => {
            *limit_hit = true;
            tracing::warn!("file watch limit reached: the file tree will not follow every folder");
        }
        // A folder that vanished while we looked.
        Err(e) => tracing::debug!(path = %path.display(), error = %e, "not watched"),
    }
}

struct Ctx {
    root: PathBuf,
    is_repo: bool,
    git_dir: Option<PathBuf>,
    /// Where refs live. Differs from `git_dir` in a worktree.
    common_dir: Option<PathBuf>,
}

impl Ctx {
    async fn new(root: &Path) -> Self {
        let is_repo = git::is_repo(root).await;
        let mut dirs = (None, None);
        if is_repo
            && let Ok(out) = git::git_try(
                root,
                &[
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-dir",
                    "--git-common-dir",
                ],
            )
            .await
            && out.success()
        {
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let mut lines = text.lines();
            dirs = (
                lines.next().map(PathBuf::from),
                lines.next().map(PathBuf::from),
            );
        }
        Self {
            root: root.to_owned(),
            is_repo,
            git_dir: dirs.0,
            common_dir: dirs.1,
        }
    }

    /// Folders worth watching under `sub` (the whole project when None): every
    /// one that holds a file git does not ignore, with the folders above it.
    async fn dirs(&self, sub: Option<&Path>) -> Vec<PathBuf> {
        let rel = match sub {
            Some(s) => match s.strip_prefix(&self.root) {
                Ok(r) => r.to_owned(),
                Err(_) => return Vec::new(),
            },
            None => PathBuf::new(),
        };
        if !self.is_repo {
            let (start, root) = (self.root.join(&rel), self.root.clone());
            return tokio::task::spawn_blocking(move || walk(&start, &root))
                .await
                .unwrap_or_default();
        }
        let rel_str = rel.to_str().unwrap_or_default().to_owned();
        let mut args = vec![
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ];
        if !rel_str.is_empty() {
            args.extend(["--", &rel_str]);
        }
        let Ok(out) = git::git_try(&self.root, &args).await else {
            return Vec::new();
        };
        let mut dirs: HashSet<&str> = HashSet::new();
        let text = String::from_utf8_lossy(&out.stdout);
        for file in text.split('\0').filter(|f| !f.is_empty()) {
            let mut end = file.len();
            while let Some(i) = file.get(..end).and_then(|p| p.rfind('/')) {
                if !dirs.insert(file.get(..i).unwrap_or_default()) {
                    break;
                }
                end = i;
            }
        }
        let mut found: Vec<PathBuf> = dirs.into_iter().map(|d| self.root.join(d)).collect();
        // Everything above a new folder is already watched, so an empty result
        // for `sub` means it is ignored or has no files yet.
        let wanted = self.root.join(&rel);
        if rel_str.is_empty() || (found.is_empty() && !self.ignored(&rel_str).await) {
            found.push(wanted);
        }
        found
    }

    async fn ignored(&self, rel: &str) -> bool {
        let dir = format!("{rel}/");
        git::git_try(&self.root, &["check-ignore", "-q", "--", &dir])
            .await
            .is_ok_and(|o| o.success())
    }

    /// Does this path inside the git folders matter? Only HEAD, the index and branches.
    fn git_change(&self, path: &Path) -> Option<bool> {
        let in_git = self
            .git_dir
            .iter()
            .chain(&self.common_dir)
            .any(|g| path.starts_with(g));
        if !in_git {
            return None;
        }
        let top = self.git_dir.as_deref().is_some_and(|g| {
            path.parent() == Some(g)
                && matches!(
                    path.file_name().and_then(|n| n.to_str()),
                    Some("HEAD" | "index")
                )
        });
        let heads = self
            .common_dir
            .as_ref()
            .is_some_and(|c| path.starts_with(c.join("refs/heads")));
        Some(top || heads)
    }
}

/// Folders without git: everything but the usual heavy ones.
fn walk(start: &Path, _root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![start.to_owned()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let skip = name
                .to_str()
                .is_some_and(|n| n == ".git" || HEAVY.contains(&n));
            if !skip && entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(entry.path());
            }
        }
        found.push(dir);
    }
    found
}

struct Task {
    ctx: Ctx,
    watcher: RecommendedWatcher,
    raw_rx: mpsc::Receiver<notify::Event>,
    overflow: Arc<AtomicBool>,
    tx: mpsc::Sender<()>,
    limit_hit: bool,
}

impl Task {
    /// True when the event is worth a signal. A new folder gets watched.
    async fn handle(&mut self, event: notify::Event) -> bool {
        if matches!(event.kind, EventKind::Access(_)) {
            return false;
        }
        let mut relevant = false;
        for path in &event.paths {
            match self.ctx.git_change(path) {
                Some(hit) => relevant |= hit,
                None => {
                    relevant = true;
                    if matches!(event.kind, EventKind::Create(_) | EventKind::Modify(_))
                        && path.is_dir()
                    {
                        self.watch_new(path).await;
                    }
                }
            }
        }
        relevant
    }

    async fn watch_new(&mut self, path: &Path) {
        for dir in self.ctx.dirs(Some(path)).await {
            add_watch(
                &mut self.watcher,
                &dir,
                RecursiveMode::NonRecursive,
                &mut self.limit_hit,
            );
        }
    }

    async fn rescan(&mut self) {
        for dir in self.ctx.dirs(None).await {
            add_watch(
                &mut self.watcher,
                &dir,
                RecursiveMode::NonRecursive,
                &mut self.limit_hit,
            );
        }
    }
}

async fn run(mut task: Task) {
    while let Some(first) = task.raw_rx.recv().await {
        let started = Instant::now();
        let mut dirty = task.handle(first).await;
        let mut last = started;
        loop {
            let until = (last + DEBOUNCE).min(started + MAX_WAIT);
            match tokio::time::timeout_at(until, task.raw_rx.recv()).await {
                Ok(Some(event)) => {
                    dirty |= task.handle(event).await;
                    last = Instant::now();
                }
                Ok(None) => return,
                Err(_) => break,
            }
        }
        if task.overflow.swap(false, Ordering::Relaxed) {
            task.rescan().await;
            dirty = true;
        }
        // A full channel means a signal is already waiting.
        if dirty && task.tx.try_send(()).is_err() && task.tx.is_closed() {
            return;
        }
    }
}
