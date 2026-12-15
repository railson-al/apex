//! Git, worktrees, PRs (via `gh`) e acesso a arquivos restrito à worktree.
//! Usa as CLIs `git`/`gh` para herdar a configuração e credenciais do usuário.

use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

pub mod github;
pub mod publication;

use apex_protocol::{
    Commit, CommitRef, FileChange, FileNode, PullRequest, RefKind, RepoStatus, Worktree,
};

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("falha ao executar {0}: {1}")]
    Spawn(String, std::io::Error),
    #[error("{cmd} falhou: {stderr}")]
    Command { cmd: String, stderr: String },
    #[error("caminho fora da worktree: {0}")]
    PathEscape(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("arquivo muito grande ({0} bytes)")]
    TooLarge(u64),
    #[error("parse: {0}")]
    Parse(String),
    #[error("worktree com alterações não commitadas ({0} arquivo(s))")]
    Dirty(usize),
}

pub type Result<T> = std::result::Result<T, GitError>;

pub const MAX_READ_BYTES: u64 = 5 * 1024 * 1024;

/// Limite de tempo de qualquer `git`/`gh`: sem ele, uma rede travada (fetch, push, PR)
/// prenderia a vaga da pipeline e o acompanhamento de PRs para sempre.
pub const COMMAND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5 * 60);

/// Roda `cmd` (com `stdin` opcional) e espera a saída por no máximo `timeout`.
/// Passado o prazo, mata o grupo de processos inteiro (`git` abre `ssh`,
/// `git-remote-https`, etc. que segurariam os pipes) e devolve erro.
pub(crate) fn output_with_timeout(
    cmd: &mut Command,
    stdin: Option<&[u8]>,
    timeout: std::time::Duration,
) -> std::io::Result<std::process::Output> {
    use std::sync::mpsc::{channel, RecvTimeoutError};
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(cmd, 0);
    let mut child = cmd.spawn()?;
    let pid = child.id();
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let text = text.to_vec();
        // fora da thread atual: um filho que não lê o stdin não pode travar a espera
        std::thread::spawn(move || {
            let _ = pipe.write_all(&text);
        });
    }
    let (done, wait) = channel::<()>();
    let watchdog = std::thread::spawn(move || {
        if wait.recv_timeout(timeout) == Err(RecvTimeoutError::Timeout) {
            kill_tree(pid);
            return true;
        }
        false
    });
    let out = child.wait_with_output();
    drop(done);
    let timed_out = watchdog.join().unwrap_or(false);
    if timed_out {
        return Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("tempo esgotado após {}s", timeout.as_secs()),
        ));
    }
    out
}

#[cfg(unix)]
fn kill_tree(pid: u32) {
    if let Ok(pid) = i32::try_from(pid) {
        // SAFETY: sinaliza só o grupo criado para este comando (`process_group(0)`).
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
}

#[cfg(not(unix))]
fn kill_tree(pid: u32) {
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .output();
}

fn run(program: &str, cwd: &Path, args: &[&str]) -> Result<String> {
    run_input(program, cwd, args, None)
}

/// Como `run`, com `input` na entrada padrão (mensagens e listas longas de caminhos).
fn run_input(program: &str, cwd: &Path, args: &[&str], input: Option<&[u8]>) -> Result<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        // `git pull` não pode abrir um editor: não há terminal
        .env("GIT_MERGE_AUTOEDIT", "no");
    let out = output_with_timeout(&mut cmd, input, COMMAND_TIMEOUT).map_err(|e| {
        if e.kind() == std::io::ErrorKind::TimedOut {
            GitError::Command {
                cmd: format!("{program} {}", args.join(" ")),
                stderr: e.to_string(),
            }
        } else {
            GitError::Spawn(program.into(), e)
        }
    })?;
    if !out.status.success() {
        // alguns erros ("nothing to commit", hooks) saem só na saída padrão
        let text = [&out.stderr, &out.stdout]
            .into_iter()
            .map(|b| String::from_utf8_lossy(b).trim().to_string())
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        return Err(GitError::Command {
            cmd: format!("{program} {}", args.join(" ")),
            stderr: text,
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn git(cwd: &Path, args: &[&str]) -> Result<String> {
    run("git", cwd, args)
}

// ---------- worktrees ----------

pub fn parse_worktrees(porcelain: &str) -> Vec<Worktree> {
    let mut out = Vec::new();
    for block in porcelain.split("\n\n").filter(|b| !b.trim().is_empty()) {
        let mut wt = Worktree {
            path: String::new(),
            branch: None,
            head: None,
            is_main: false,
            locked: false,
        };
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("worktree ") {
                wt.path = p.to_string();
            } else if let Some(h) = line.strip_prefix("HEAD ") {
                wt.head = Some(h.to_string());
            } else if let Some(b) = line.strip_prefix("branch ") {
                wt.branch = Some(b.trim_start_matches("refs/heads/").to_string());
            } else if line.starts_with("locked") {
                wt.locked = true;
            }
        }
        if !wt.path.is_empty() {
            out.push(wt);
        }
    }
    if let Some(first) = out.first_mut() {
        first.is_main = true;
    }
    out
}

pub fn list_worktrees(repo: &Path) -> Result<Vec<Worktree>> {
    Ok(parse_worktrees(&git(
        repo,
        &["worktree", "list", "--porcelain"],
    )?))
}

/// Cria worktree em `path`. Se `new_branch`, cria o branch a partir de `base` (ou HEAD);
/// se o branch já existir (ex.: sobra de uma worktree removida), ele é reaproveitado
/// e `base` é ignorado.
pub fn add_worktree(
    repo: &Path,
    path: &Path,
    branch: &str,
    new_branch: bool,
    base: Option<&str>,
) -> Result<()> {
    validate_ref(branch)?;
    if !path.is_absolute() {
        return Err(GitError::PathEscape(path.to_string_lossy().into_owned()));
    }
    // registros de worktrees cujas pastas foram apagadas bloqueiam o branch
    let _ = git(repo, &["worktree", "prune"]);
    let p = path.to_string_lossy();
    let mut args = vec!["worktree", "add"];
    if new_branch && !branch_exists(repo, branch) {
        args.extend(["-b", branch, "--", &p]);
        if let Some(b) = base {
            validate_ref(b)?;
            args.push(b);
        }
    } else {
        args.extend(["--", &p, branch]);
    }
    git(repo, &args).map(|_| ())
}

/// Branch atual (`None` = HEAD destacado). Funciona em repositório sem commits.
pub fn current_branch(repo: &Path) -> Result<Option<String>> {
    match git(repo, &["symbolic-ref", "-q", "HEAD"]) {
        Ok(s) => Ok(s.trim().strip_prefix("refs/heads/").map(str::to_string)),
        // `-q` sai com 1 e sem stderr quando o HEAD está destacado
        Err(GitError::Command { stderr, .. }) if stderr.is_empty() => Ok(None),
        Err(e) => Err(e),
    }
}

/// Branches locais e remotas (`origin/x` vira `x`, sem `HEAD`, sem duplicatas).
/// A branch atual vem primeiro; o resto em ordem alfabética.
pub fn branches(repo: &Path) -> Result<Vec<String>> {
    let raw = git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let mut set = std::collections::BTreeSet::new();
    for line in raw.lines() {
        let name = if let Some(b) = line.strip_prefix("refs/heads/") {
            b
        } else if let Some(r) = line.strip_prefix("refs/remotes/") {
            // remoto: descarta o nome do remote (primeiro segmento)
            match r.split_once('/') {
                Some((_, b)) => b,
                None => continue,
            }
        } else {
            continue;
        };
        if name.is_empty() || name == "HEAD" {
            continue;
        }
        set.insert(name.to_string());
    }
    let mut out: Vec<String> = Vec::with_capacity(set.len());
    if let Some(cur) = current_branch(repo)? {
        if set.remove(&cur) {
            out.push(cur);
        }
    }
    out.extend(set);
    Ok(out)
}

/// O branch local `name` existe?
pub fn branch_exists(repo: &Path, name: &str) -> bool {
    let r = format!("refs/heads/{name}");
    git(repo, &["show-ref", "--verify", "--quiet", &r]).is_ok()
}

/// Busca `branch` do remote `remote` (ex.: `origin`) e atualiza `remote/branch`.
/// Best-effort: sem o remote configurado, não faz nada e retorna `Ok(())`.
/// Com o remote presente, falhas (rede, branch inexistente) voltam como erro e
/// cabe ao chamador decidir se ignora.
pub fn fetch(repo: &Path, remote: &str, branch: &str) -> Result<()> {
    validate_ref(remote)?;
    validate_ref(branch)?;
    if git(repo, &["remote", "get-url", remote]).is_err() {
        return Ok(());
    }
    git(repo, &["fetch", "--quiet", remote, branch]).map(|_| ())
}

/// A referência remota `name` (ex.: `origin/main`) existe localmente?
/// Não consulta a rede; nomes inválidos viram `false`.
pub fn remote_branch_exists(repo: &Path, name: &str) -> bool {
    if validate_ref(name).is_err() {
        return false;
    }
    let r = format!("refs/remotes/{name}");
    git(repo, &["show-ref", "--verify", "--quiet", &r]).is_ok()
}

/// Garante que `pattern` está em `info/exclude` do repositório (o arquivo
/// compartilhado por todas as worktrees). Cria o arquivo se faltar e não duplica
/// a linha.
pub fn ensure_info_exclude(repo: &Path, pattern: &str) -> Result<()> {
    let pattern = pattern.trim();
    if pattern.is_empty() || pattern.contains(['\n', '\r']) {
        return Err(GitError::Parse(format!("padrão inválido: {pattern:?}")));
    }
    let raw = git(repo, &["rev-parse", "--git-path", "info/exclude"])?;
    let rel = PathBuf::from(raw.trim());
    let file = if rel.is_absolute() {
        rel
    } else {
        repo.join(rel)
    };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let current = match std::fs::read_to_string(&file) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    if current.lines().any(|l| l.trim() == pattern) {
        return Ok(());
    }
    let mut out = current;
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(pattern);
    out.push('\n');
    std::fs::write(&file, out)?;
    Ok(())
}

pub fn remove_worktree(repo: &Path, path: &Path, force: bool) -> Result<()> {
    let p = path.to_string_lossy();
    // checagem própria (independe do idioma/texto do git); pasta sumida não bloqueia
    if !force && path.exists() {
        let dirty = git(path, &["status", "--porcelain"])?.lines().count();
        if dirty > 0 {
            return Err(GitError::Dirty(dirty));
        }
    }
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&p);
    git(repo, &args).map(|_| ())
}

/// Bloqueia refs que poderiam virar flags da CLI.
pub fn validate_ref(r: &str) -> Result<()> {
    if r.is_empty()
        || r.starts_with('-')
        || r.contains("..")
        || r.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(GitError::Parse(format!("ref inválida: {r:?}")));
    }
    Ok(())
}

// ---------- status / diff / log ----------

pub fn parse_status(porcelain: &str) -> RepoStatus {
    let mut st = RepoStatus {
        branch: None,
        upstream: None,
        ahead: 0,
        behind: 0,
        changes: vec![],
    };
    for line in porcelain.lines() {
        if let Some(head) = line.strip_prefix("## ") {
            let (names, counts) = match head.find(" [") {
                Some(i) => (&head[..i], Some(&head[i + 2..head.len().saturating_sub(1)])),
                None => (head, None),
            };
            let mut parts = names.splitn(2, "...");
            let b = parts.next().unwrap_or_default();
            st.branch = b
                .strip_prefix("No commits yet on ")
                .or(Some(b))
                .map(str::to_string);
            st.upstream = parts.next().map(str::to_string);
            for c in counts.unwrap_or_default().split(", ") {
                if let Some(n) = c.strip_prefix("ahead ") {
                    st.ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = c.strip_prefix("behind ") {
                    st.behind = n.parse().unwrap_or(0);
                }
            }
        } else if line.len() > 3 {
            let path = &line[3..];
            let code = &line[..2];
            let (orig, path) = match path.split_once(" -> ") {
                Some((o, p)) if code.contains(['R', 'C']) => (Some(o), p),
                _ => (None, path),
            };
            let unquote = |s: &str| s.trim_matches('"').to_string();
            st.changes.push(FileChange {
                code: code.to_string(),
                path: unquote(path),
                orig_path: orig.map(unquote),
            });
        }
    }
    st
}

pub fn status(wt: &Path) -> Result<RepoStatus> {
    Ok(parse_status(&git(
        wt,
        &[
            // consultado em segundo plano: não pode disputar o index.lock com os agentes
            "--no-optional-locks",
            // nomes acentuados sem escape octal
            "-c",
            "core.quotePath=false",
            "status",
            "--porcelain=v1",
            "-b",
            "--untracked-files=all",
        ],
    )?))
}

/// Diff da worktree contra HEAD (ou de um arquivo específico).
/// Diff só do índice (`staged = true`) ou só da working tree (`false`).
pub fn diff_scoped(wt: &Path, file: Option<&str>, staged: bool) -> Result<String> {
    let mut args = vec!["diff", "--no-color"];
    if staged {
        args.push("--cached");
    }
    let safe;
    if let Some(f) = file {
        safe = safe_relative(f)?;
        args.push("--");
        args.push(&safe);
    }
    git(wt, &args)
}

pub fn diff(wt: &Path, file: Option<&str>) -> Result<String> {
    let mut args = vec!["diff", "HEAD", "--no-color"];
    let safe;
    if let Some(f) = file {
        safe = safe_relative(f)?;
        args.push("--");
        args.push(&safe);
    }
    match git(wt, &args) {
        Ok(s) => Ok(s),
        // Repo sem commits ainda: diff do índice
        Err(GitError::Command { .. }) => git(wt, &["diff", "--no-color"]),
        Err(e) => Err(e),
    }
}

const LOG_SEP: char = '\u{1f}';

pub fn parse_log(raw: &str) -> Vec<Commit> {
    raw.lines()
        .filter_map(|l| {
            let mut it = l.split(LOG_SEP);
            Some(Commit {
                hash: it.next()?.to_string(),
                author: it.next()?.to_string(),
                date: it.next()?.to_string(),
                subject: it.next().unwrap_or_default().to_string(),
                parents: it
                    .next()
                    .unwrap_or_default()
                    .split_whitespace()
                    .map(str::to_string)
                    .collect(),
                refs: parse_refs(it.next().unwrap_or_default()),
            })
        })
        .collect()
}

/// Decoração `%D` com `--decorate=full`: "HEAD -> refs/heads/main, tag: refs/tags/v1".
fn parse_refs(raw: &str) -> Vec<CommitRef> {
    raw.split(", ")
        .filter_map(|r| {
            let (kind, name) = if let Some(n) = r.strip_prefix("HEAD -> refs/heads/") {
                (RefKind::Head, n)
            } else if r == "HEAD" {
                (RefKind::Head, r)
            } else if let Some(n) = r.strip_prefix("tag: refs/tags/") {
                (RefKind::Tag, n)
            } else if let Some(n) = r.strip_prefix("refs/heads/") {
                (RefKind::Branch, n)
            } else {
                // "origin/HEAD" só repete o branch padrão
                let n = r
                    .strip_prefix("refs/remotes/")
                    .filter(|n| !n.ends_with("/HEAD"))?;
                (RefKind::Remote, n)
            };
            Some(CommitRef {
                name: name.to_string(),
                kind,
            })
        })
        .collect()
}

pub fn log(wt: &Path, limit: usize) -> Result<Vec<Commit>> {
    let n = format!("-n{}", limit.clamp(1, 500));
    let mut args = vec![
        "log",
        &n,
        "--topo-order",
        "--decorate=full",
        "--pretty=format:%h%x1f%an%x1f%aI%x1f%s%x1f%p%x1f%D",
        "HEAD",
    ];
    // inclui o que já foi buscado do remoto e ainda não está no branch local
    if git(wt, &["rev-parse", "--verify", "--quiet", "@{upstream}"]).is_ok() {
        args.push("@{upstream}");
    }
    args.push("--");
    match git(wt, &args) {
        Ok(s) => Ok(parse_log(&s)),
        Err(GitError::Command { stderr, .. })
            if stderr.contains("does not have any commits")
                || stderr.contains("bad revision 'HEAD'") =>
        {
            Ok(vec![])
        }
        Err(e) => Err(e),
    }
}

// ---------- índice, commit e remoto ----------

/// Roda `git <args>` sobre `paths` (literais: `[id].tsx` não é glob), lidos da
/// entrada padrão para não esbarrar no limite de tamanho da linha de comando.
fn git_paths(wt: &Path, args: &[&str], paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    for p in paths {
        safe_relative(p)?;
    }
    let mut full = vec!["--literal-pathspecs"];
    full.extend(args);
    full.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
    run_input("git", wt, &full, Some(paths.join("\0").as_bytes())).map(|_| ())
}

/// Prepara `paths` (ou tudo, se `None`), inclusive exclusões.
pub fn stage(wt: &Path, paths: Option<&[String]>) -> Result<()> {
    match paths {
        Some(p) => git_paths(wt, &["add", "-A"], p),
        None => git(wt, &["add", "-A"]).map(|_| ()),
    }
}

/// Tira `paths` (ou tudo) do índice. O conteúdo no disco não muda.
pub fn unstage(wt: &Path, paths: Option<&[String]>) -> Result<()> {
    match paths {
        Some(p) => git_paths(wt, &["reset", "-q"], p),
        None => git(wt, &["reset", "-q"]).map(|_| ()),
    }
}

/// Descarta o que está fora do índice: rastreados voltam à versão do índice e
/// não rastreados são apagados. O que já foi preparado é preservado.
pub fn discard(wt: &Path, paths: &[String]) -> Result<()> {
    for p in paths {
        safe_relative(p)?;
    }
    let untracked: std::collections::HashSet<String> = status(wt)?
        .changes
        .into_iter()
        .filter(|c| c.code == "??")
        .map(|c| c.path)
        .collect();
    let (new, tracked): (Vec<String>, Vec<String>) =
        paths.iter().cloned().partition(|p| untracked.contains(p));
    git_paths(wt, &["restore", "--worktree"], &tracked)?;
    // `git clean` não lê caminhos da entrada padrão
    for chunk in new.chunks(200) {
        let mut args = vec!["--literal-pathspecs", "clean", "-f", "-q", "--"];
        args.extend(chunk.iter().map(String::as_str));
        git(wt, &args)?;
    }
    Ok(())
}

/// Cria um commit com o índice. `all` prepara tudo antes; `amend` refaz o último
/// commit (mensagem vazia mantém a atual).
pub fn commit(wt: &Path, message: &str, all: bool, amend: bool) -> Result<()> {
    let message = message.trim();
    if message.is_empty() && !amend {
        return Err(GitError::Parse("escreva uma mensagem de commit".into()));
    }
    if all {
        stage(wt, None)?;
    }
    let mut args = vec!["commit", "-q"];
    if amend {
        args.push("--amend");
    }
    if message.is_empty() {
        args.push("--no-edit");
        return git(wt, &args).map(|_| ());
    }
    args.extend(["-F", "-"]);
    run_input("git", wt, &args, Some(message.as_bytes())).map(|_| ())
}

pub fn fetch_all(wt: &Path) -> Result<()> {
    git(wt, &["fetch", "--prune"]).map(|_| ())
}

pub fn pull(wt: &Path) -> Result<()> {
    git(wt, &["pull"]).map(|_| ())
}

/// Envia o branch atual; sem upstream, publica-o no `origin` (ou no único remoto).
pub fn push(wt: &Path) -> Result<()> {
    if git(wt, &["rev-parse", "--verify", "--quiet", "@{upstream}"]).is_ok() {
        return git(wt, &["push"]).map(|_| ());
    }
    let remotes = git(wt, &["remote"])?;
    let remote = remotes
        .lines()
        .find(|r| *r == "origin")
        .or_else(|| remotes.lines().next())
        .ok_or_else(|| GitError::Parse("este repositório não tem um remoto configurado".into()))?;
    git(wt, &["push", "-u", remote, "HEAD"]).map(|_| ())
}

// ---------- PRs (gh) ----------

pub fn parse_prs(json: &str) -> Result<Vec<PullRequest>> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|e| GitError::Parse(e.to_string()))?;
    let arr = v
        .as_array()
        .ok_or_else(|| GitError::Parse("esperado array".into()))?;
    Ok(arr
        .iter()
        .map(|p| PullRequest {
            number: p["number"].as_u64().unwrap_or(0),
            title: p["title"].as_str().unwrap_or_default().into(),
            state: p["state"].as_str().unwrap_or_default().into(),
            author: p["author"]["login"].as_str().unwrap_or_default().into(),
            head_ref: p["headRefName"].as_str().unwrap_or_default().into(),
            url: p["url"].as_str().unwrap_or_default().into(),
            is_draft: p["isDraft"].as_bool().unwrap_or(false),
        })
        .collect())
}

pub fn pull_requests(wt: &Path) -> Result<Vec<PullRequest>> {
    parse_prs(&run(
        "gh",
        wt,
        &[
            "pr",
            "list",
            "--limit",
            "50",
            "--json",
            "number,title,state,author,headRefName,url,isDraft",
        ],
    )?)
}

// ---------- arquivos ----------

/// Valida caminho relativo: sem absolutos, sem `..`.
fn safe_relative(rel: &str) -> Result<String> {
    let p = Path::new(rel);
    if p.is_absolute()
        || p.components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(GitError::PathEscape(rel.to_string()));
    }
    Ok(rel.to_string())
}

/// Resolve `rel` dentro de `root`, seguindo symlinks e garantindo que não escapa.
pub fn resolve_in_root(root: &Path, rel: &str) -> Result<PathBuf> {
    safe_relative(rel)?;
    let root = root.canonicalize()?;
    let target = root.join(rel);
    let check = if target.exists() {
        target.canonicalize()?
    } else {
        let parent = target
            .parent()
            .ok_or_else(|| GitError::PathEscape(rel.into()))?;
        parent
            .canonicalize()?
            .join(target.file_name().unwrap_or_default())
    };
    if !check.starts_with(&root) {
        return Err(GitError::PathEscape(rel.to_string()));
    }
    Ok(check)
}

pub fn read_file(root: &Path, rel: &str) -> Result<String> {
    let p = resolve_in_root(root, rel)?;
    let meta = p.metadata()?;
    // FIFOs/dispositivos bloqueariam a leitura indefinidamente.
    if !meta.is_file() {
        return Err(GitError::Parse(format!("não é um arquivo regular: {rel}")));
    }
    let len = meta.len();
    if len > MAX_READ_BYTES {
        return Err(GitError::TooLarge(len));
    }
    let bytes = std::fs::read(p)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn write_file(root: &Path, rel: &str, content: &str) -> Result<()> {
    // Symlink pendente passaria pela checagem do pai e seria seguido por fs::write.
    let raw = root.join(rel);
    if let Ok(m) = raw.symlink_metadata() {
        if m.file_type().is_symlink() && !raw.exists() {
            return Err(GitError::PathEscape(rel.to_string()));
        }
    }
    let p = resolve_in_root(root, rel)?;
    if p.exists() && !p.is_file() {
        return Err(GitError::Parse(format!("não é um arquivo regular: {rel}")));
    }
    std::fs::write(p, content)?;
    Ok(())
}

/// Monta árvore a partir de uma lista de caminhos relativos (`a/b/c.rs`).
pub fn build_tree(paths: &[String]) -> Vec<FileNode> {
    fn insert(nodes: &mut Vec<FileNode>, parts: &[&str], prefix: &str) {
        let Some((head, rest)) = parts.split_first() else {
            return;
        };
        let path = if prefix.is_empty() {
            head.to_string()
        } else {
            format!("{prefix}/{head}")
        };
        let is_dir = !rest.is_empty();
        let idx = match nodes
            .iter()
            .position(|n| n.name == *head && n.is_dir == is_dir)
        {
            Some(i) => i,
            None => {
                nodes.push(FileNode {
                    name: head.to_string(),
                    path: path.clone(),
                    is_dir,
                    children: vec![],
                });
                nodes.len() - 1
            }
        };
        insert(&mut nodes[idx].children, rest, &path);
    }
    fn sort(nodes: &mut [FileNode]) {
        nodes.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        for n in nodes {
            sort(&mut n.children);
        }
    }
    let mut root = Vec::new();
    for p in paths {
        let parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
        insert(&mut root, &parts, "");
    }
    sort(&mut root);
    root
}

/// Árvore de arquivos respeitando `.gitignore` (rastreados + não rastreados não ignorados).
pub fn file_tree(wt: &Path) -> Result<Vec<FileNode>> {
    let raw = git(wt, &["ls-files", "-co", "--exclude-standard", "-z"])?;
    let paths: Vec<String> = raw
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    Ok(build_tree(&paths))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        git(p, &["init", "-q", "-b", "main"]).unwrap();
        git(p, &["config", "user.email", "t@t"]).unwrap();
        git(p, &["config", "user.name", "t"]).unwrap();
        std::fs::write(p.join("a.txt"), "1\n").unwrap();
        std::fs::create_dir(p.join("src")).unwrap();
        std::fs::write(p.join("src/main.rs"), "fn main(){}\n").unwrap();
        std::fs::write(p.join(".gitignore"), "target/\n").unwrap();
        git(p, &["add", "."]).unwrap();
        git(p, &["commit", "-qm", "init"]).unwrap();
        d
    }

    #[test]
    fn parses_worktree_porcelain() {
        let raw = "worktree /r\nHEAD abc\nbranch refs/heads/main\n\nworktree /r2\nHEAD def\ndetached\nlocked\n";
        let w = parse_worktrees(raw);
        assert_eq!(w.len(), 2);
        assert!(w[0].is_main && w[0].branch.as_deref() == Some("main"));
        assert!(!w[1].is_main && w[1].branch.is_none() && w[1].locked);
    }

    #[test]
    fn worktree_lifecycle() {
        let r = repo();
        let wt = r.path().join("wt-feat");
        add_worktree(r.path(), &wt, "feat/x", true, None).unwrap();
        let list = list_worktrees(r.path()).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|w| w.branch.as_deref() == Some("feat/x")));
        remove_worktree(r.path(), &wt, false).unwrap();
        assert_eq!(list_worktrees(r.path()).unwrap().len(), 1);
    }

    #[test]
    fn remove_dirty_worktree_needs_force() {
        let r = repo();
        let wt = r.path().join("wt-dirty");
        add_worktree(r.path(), &wt, "feat/dirty", true, None).unwrap();
        std::fs::write(wt.join("novo.txt"), "x").unwrap();
        assert!(matches!(
            remove_worktree(r.path(), &wt, false),
            Err(GitError::Dirty(1))
        ));
        assert!(wt.exists());
        remove_worktree(r.path(), &wt, true).unwrap();
        assert!(!wt.exists());
    }

    #[test]
    fn recreating_worktree_reuses_leftover_branch() {
        let r = repo();
        let wt = r.path().join("wt-ui");
        add_worktree(r.path(), &wt, "ui-improve", true, None).unwrap();
        remove_worktree(r.path(), &wt, false).unwrap();
        assert!(branch_exists(r.path(), "ui-improve"));
        // de novo, com "nova branch": reaproveita a que sobrou
        add_worktree(r.path(), &wt, "ui-improve", true, None).unwrap();
        assert!(list_worktrees(r.path())
            .unwrap()
            .iter()
            .any(|w| w.branch.as_deref() == Some("ui-improve")));
        // pasta apagada à mão: o registro órfão é podado antes de recriar
        remove_worktree(r.path(), &wt, true).ok();
        add_worktree(r.path(), &wt, "ui-improve", true, None).unwrap();
        std::fs::remove_dir_all(&wt).unwrap();
        add_worktree(r.path(), &wt, "ui-improve", true, None).unwrap();
        assert!(wt.join(".git").exists());
    }

    #[test]
    fn rejects_flag_like_refs() {
        let r = repo();
        assert!(add_worktree(r.path(), &r.path().join("x"), "--force", true, None).is_err());
        assert!(add_worktree(r.path(), &r.path().join("x"), "a b", true, None).is_err());
        assert!(add_worktree(r.path(), Path::new("--lock"), "ok", true, None).is_err());
    }

    #[test]
    fn parses_status_header_and_changes() {
        let s = parse_status(
            "## main...origin/main [ahead 2, behind 1]\n M a.txt\n?? new.rs\nR  old -> new\n",
        );
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.upstream.as_deref(), Some("origin/main"));
        assert_eq!((s.ahead, s.behind), (2, 1));
        assert_eq!(s.changes.len(), 3);
        assert_eq!(s.changes[2].path, "new");
        assert_eq!(
            parse_status("## No commits yet on main\n")
                .branch
                .as_deref(),
            Some("main")
        );
    }

    #[test]
    fn status_diff_log_on_real_repo() {
        let r = repo();
        std::fs::write(r.path().join("a.txt"), "2\n").unwrap();
        std::fs::write(r.path().join("b.txt"), "x").unwrap();
        let st = status(r.path()).unwrap();
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert!(st
            .changes
            .iter()
            .any(|c| c.path == "a.txt" && c.code == " M"));
        assert!(st
            .changes
            .iter()
            .any(|c| c.path == "b.txt" && c.code == "??"));
        assert!(diff(r.path(), Some("a.txt")).unwrap().contains("+2"));
        let l = log(r.path(), 10).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].subject, "init");
    }

    fn codes(r: &Path) -> Vec<(String, String)> {
        let mut v: Vec<_> = status(r)
            .unwrap()
            .changes
            .into_iter()
            .map(|c| (c.path, c.code))
            .collect();
        v.sort();
        v
    }
    fn has(r: &Path, path: &str, code: &str) -> bool {
        codes(r).contains(&(path.into(), code.into()))
    }

    #[test]
    fn stage_unstage_and_commit() {
        let r = repo();
        let p = r.path();
        std::fs::write(p.join("a.txt"), "2\n").unwrap();
        std::fs::write(p.join("ação nova.txt"), "x").unwrap();
        std::fs::remove_file(p.join("src/main.rs")).unwrap();
        stage(p, Some(&["ação nova.txt".into(), "src/main.rs".into()])).unwrap();
        assert!(has(p, "ação nova.txt", "A ") && has(p, "src/main.rs", "D "));
        assert!(has(p, "a.txt", " M"));
        unstage(p, Some(&["src/main.rs".into()])).unwrap();
        assert!(has(p, "src/main.rs", " D"));

        assert!(commit(p, "  ", false, false).is_err());
        commit(p, "-x parcial", false, false).unwrap();
        assert!(has(p, "a.txt", " M"), "só o índice entra no commit");
        commit(p, "resto", true, false).unwrap();
        assert!(codes(p).is_empty());
        commit(p, "", false, true).unwrap();
        commit(p, "corrigido", false, true).unwrap();
        let l = log(p, 10).unwrap();
        let subjects: Vec<_> = l.iter().map(|c| c.subject.as_str()).collect();
        assert_eq!(subjects, ["corrigido", "-x parcial", "init"]);
        assert_eq!(l[0].parents, [l[1].hash.clone()]);
        assert_eq!(l[0].refs[0].name, "main");
        assert_eq!(l[0].refs[0].kind, RefKind::Head);
        let e = commit(p, "vazio", false, false).unwrap_err().to_string();
        assert!(
            e.contains("nothing to commit") || e.contains("nada a"),
            "{e}"
        );
    }

    #[test]
    fn discard_keeps_index_and_treats_paths_literally() {
        let r = repo();
        let p = r.path();
        std::fs::write(p.join("a.txt"), "indice\n").unwrap();
        stage(p, None).unwrap();
        std::fs::write(p.join("a.txt"), "disco\n").unwrap();
        std::fs::write(p.join("[ab].txt"), "novo").unwrap();
        std::fs::write(p.join("b.txt"), "fica").unwrap();
        discard(p, &["a.txt".into(), "[ab].txt".into()]).unwrap();
        assert_eq!(read_file(p, "a.txt").unwrap(), "indice\n");
        assert!(!p.join("[ab].txt").exists());
        assert!(p.join("b.txt").exists(), "o nome com colchetes não é glob");
        assert!(matches!(
            discard(p, &["../x".into()]),
            Err(GitError::PathEscape(_))
        ));
    }

    #[test]
    fn rename_reports_original_path() {
        let r = repo();
        std::fs::rename(r.path().join("a.txt"), r.path().join("z.txt")).unwrap();
        stage(r.path(), None).unwrap();
        let c = status(r.path()).unwrap().changes.remove(0);
        assert_eq!(
            (c.path.as_str(), c.orig_path.as_deref()),
            ("z.txt", Some("a.txt"))
        );
    }

    #[test]
    fn push_publishes_then_fetch_shows_incoming_and_pull_merges() {
        let r = repo();
        let p = r.path();
        assert!(push(p).unwrap_err().to_string().contains("remoto"));
        let bare = tempfile::tempdir().unwrap();
        git(bare.path(), &["init", "-q", "--bare", "-b", "main"]).unwrap();
        let url = bare.path().to_string_lossy().into_owned();
        git(p, &["remote", "add", "origin", &url]).unwrap();
        push(p).unwrap();
        assert_eq!(status(p).unwrap().upstream.as_deref(), Some("origin/main"));

        let other = tempfile::tempdir().unwrap();
        let o = other.path();
        git(o, &["clone", "-q", &url, "."]).unwrap();
        git(o, &["config", "user.email", "t@t"]).unwrap();
        git(o, &["config", "user.name", "t"]).unwrap();
        std::fs::write(o.join("remoto.txt"), "x").unwrap();
        commit(o, "remoto", true, false).unwrap();
        push(o).unwrap();

        fetch_all(p).unwrap();
        assert_eq!(status(p).unwrap().behind, 1);
        let l = log(p, 10).unwrap();
        assert_eq!(l[0].subject, "remoto");
        assert_eq!(l[0].refs[0].kind, RefKind::Remote);
        pull(p).unwrap();
        assert!(p.join("remoto.txt").exists());
    }

    #[test]
    fn repo_without_commits() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        git(p, &["init", "-q", "-b", "main"]).unwrap();
        std::fs::write(p.join("a"), "1").unwrap();
        assert!(log(p, 10).unwrap().is_empty());
        stage(p, None).unwrap();
        unstage(p, Some(&["a".into()])).unwrap();
        assert!(has(p, "a", "??"));
    }

    #[test]
    fn parses_gh_pr_json() {
        let j = r#"[{"number":3,"title":"T","state":"OPEN","author":{"login":"me"},"headRefName":"f","url":"u","isDraft":true}]"#;
        let p = parse_prs(j).unwrap();
        assert_eq!(p[0].number, 3);
        assert_eq!(p[0].author, "me");
        assert!(p[0].is_draft);
        assert!(parse_prs("{}").is_err());
    }

    #[test]
    fn tree_respects_gitignore_and_sorts_dirs_first() {
        let r = repo();
        std::fs::create_dir(r.path().join("target")).unwrap();
        std::fs::write(r.path().join("target/x"), "").unwrap();
        let t = file_tree(r.path()).unwrap();
        let names: Vec<_> = t.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["src", ".gitignore", "a.txt"]);
        assert_eq!(t[0].children[0].path, "src/main.rs");
    }

    #[test]
    fn file_access_is_confined_to_root() {
        let r = repo();
        assert_eq!(read_file(r.path(), "a.txt").unwrap(), "1\n");
        write_file(r.path(), "src/new.rs", "x").unwrap();
        assert_eq!(read_file(r.path(), "src/new.rs").unwrap(), "x");
        assert!(matches!(
            read_file(r.path(), "../etc/passwd"),
            Err(GitError::PathEscape(_))
        ));
        assert!(matches!(
            read_file(r.path(), "/etc/passwd"),
            Err(GitError::PathEscape(_))
        ));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", r.path().join("link")).unwrap();
            assert!(matches!(
                read_file(r.path(), "link/hostname"),
                Err(GitError::PathEscape(_))
            ));
            let outside = tempfile::tempdir().unwrap();
            let victim = outside.path().join("victim");
            std::os::unix::fs::symlink(&victim, r.path().join("dangling")).unwrap();
            assert!(write_file(r.path(), "dangling", "x").is_err());
            assert!(!victim.exists(), "escreveu fora da worktree");
            assert!(
                read_file(r.path(), "src").is_err(),
                "diretório não é arquivo"
            );
        }
    }

    #[test]
    fn current_branch_and_branches_list() {
        let r = repo();
        let p = r.path();
        assert_eq!(current_branch(p).unwrap().as_deref(), Some("main"));
        git(p, &["branch", "feat/a"]).unwrap();
        // remotos: origin/main (duplicada da local), origin/feat/b e origin/HEAD
        git(p, &["update-ref", "refs/remotes/origin/main", "HEAD"]).unwrap();
        git(p, &["update-ref", "refs/remotes/origin/feat/b", "HEAD"]).unwrap();
        git(
            p,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ],
        )
        .unwrap();
        git(p, &["checkout", "-q", "feat/a"]).unwrap();
        let list = branches(p).unwrap();
        assert_eq!(
            list,
            ["feat/a", "feat/b", "main"],
            "atual primeiro, sem HEAD nem duplicatas"
        );
        assert_eq!(current_branch(p).unwrap().as_deref(), Some("feat/a"));
    }

    #[test]
    fn fetch_without_remote_is_a_noop() {
        let r = repo();
        fetch(r.path(), "origin", "main").unwrap();
        assert!(!remote_branch_exists(r.path(), "origin/main"));
        assert!(fetch(r.path(), "origin", "-x").is_err(), "ref inválida");
    }

    #[test]
    fn fetch_from_local_remote_updates_tracking_branch() {
        let origin = repo();
        let o = origin.path();
        let dest = tempfile::tempdir().unwrap();
        let c = dest.path().join("clone");
        git(
            dest.path(),
            &["clone", "-q", o.to_str().unwrap(), c.to_str().unwrap()],
        )
        .unwrap();
        assert!(
            remote_branch_exists(&c, "origin/main"),
            "clone já traz origin/main"
        );
        assert!(!remote_branch_exists(&c, "origin/novo"));

        // branch nova só no remote: fetch a traz para origin/novo
        git(o, &["branch", "novo"]).unwrap();
        fetch(&c, "origin", "novo").unwrap();
        assert!(remote_branch_exists(&c, "origin/novo"));
        // remote existe, branch não: erro (quem chama decide se ignora)
        assert!(fetch(&c, "origin", "nao-existe").is_err());
        assert!(!remote_branch_exists(&c, "--x"));
    }

    #[test]
    fn remote_branch_exists_matches_refs_only() {
        let r = repo();
        let p = r.path();
        git(p, &["update-ref", "refs/remotes/origin/feat/b", "HEAD"]).unwrap();
        assert!(remote_branch_exists(p, "origin/feat/b"));
        assert!(!remote_branch_exists(p, "origin/feat"));
        assert!(
            !remote_branch_exists(p, "feat/b"),
            "sem o prefixo do remote"
        );
    }

    #[test]
    fn info_exclude_is_created_once_and_ignores_files() {
        let r = repo();
        let p = r.path();
        ensure_info_exclude(p, ".apex/").unwrap();
        ensure_info_exclude(p, ".apex/").unwrap();
        let raw = git(p, &["rev-parse", "--git-path", "info/exclude"]).unwrap();
        let text = std::fs::read_to_string(p.join(raw.trim())).unwrap();
        assert_eq!(text.lines().filter(|l| *l == ".apex/").count(), 1);

        std::fs::create_dir(p.join(".apex")).unwrap();
        std::fs::write(p.join(".apex/anexo.txt"), "x").unwrap();
        let st = status(p).unwrap();
        assert!(
            st.changes.iter().all(|c| !c.path.starts_with(".apex")),
            "{:?}",
            st.changes
        );

        assert!(ensure_info_exclude(p, "a\nb").is_err());
        assert!(ensure_info_exclude(p, "  ").is_err());
    }

    #[test]
    fn info_exclude_keeps_existing_content() {
        let r = repo();
        let p = r.path();
        let raw = git(p, &["rev-parse", "--git-path", "info/exclude"]).unwrap();
        let file = p.join(raw.trim());
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "# comentário").unwrap();
        ensure_info_exclude(p, ".apex/").unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "# comentário\n.apex/\n"
        );
    }

    #[test]
    fn detached_head_has_no_current_branch() {
        let r = repo();
        let p = r.path();
        git(p, &["checkout", "-q", "--detach"]).unwrap();
        assert_eq!(current_branch(p).unwrap(), None);
        assert_eq!(branches(p).unwrap(), ["main"]);
    }

    #[cfg(unix)]
    #[test]
    fn command_timeout_kills_the_whole_process_group() {
        let started = std::time::Instant::now();
        // o `sleep` neto segura os pipes: sem matar o grupo, a espera não terminaria
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 30 & wait"]);
        let err =
            output_with_timeout(&mut cmd, None, std::time::Duration::from_millis(300)).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        // comando rápido não é afetado
        let mut ok = Command::new("echo");
        ok.arg("oi");
        let out = output_with_timeout(&mut ok, None, std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "oi");
    }
}
