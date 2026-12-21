//! `apex`: a small headless front end over `apex-core`, for development and end-to-end
//! tests. The data folder is `~/.apex`, or `APEX_HOME`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use apex_core::accounts::SystemKeychain;
use apex_core::engine::{Engine, EngineConfig};
use apex_core::model::{
    Account, AccountKind, AccountState, BaseRef, Event, ItemBody, ItemId, NewTask, NewThread, Note,
    Permission, PermissionDecision, Project, Provider, Selection, Status, Thread, ThreadId,
    Workspace,
};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::broadcast;

const USAGE: &str = "\
apex: run coding agents from the terminal

  apex accounts [add claude|codex NAME]
  apex projects [add PATH [--trust]]
  apex run PROJECT \"prompt\" [--account A] [--model M] [--effort E] [--permission full|ask|auto|chat]
                                [--branch B | --worktree [--base origin/B|B]]
  apex resume THREAD [\"text\"]
  apex threads
  apex task PROJECT \"title\" [\"description\"]
  apex approve THREAD
  apex program NAME PATH          (claude, codex, git or gh)

PROJECT, THREAD and A can be a name, an id or the start of an id.
Data lives in ~/.apex, or in APEX_HOME.";

/// Flags and positional arguments, split.
#[derive(Default)]
struct Args {
    pos: Vec<String>,
    account: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    permission: Option<String>,
    trust: bool,
    /// Switch the project folder to this branch first.
    branch: Option<String>,
    /// Work in a new worktree instead of the project folder.
    worktree: bool,
    base: Option<String>,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Args> {
    let mut out = Args::default();
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().with_context(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--account" => out.account = Some(value("--account")?),
            "--model" => out.model = Some(value("--model")?),
            "--effort" => out.effort = Some(value("--effort")?),
            "--permission" => out.permission = Some(value("--permission")?),
            "--trust" => out.trust = true,
            "--branch" => out.branch = Some(value("--branch")?),
            "--worktree" => out.worktree = true,
            "--base" => out.base = Some(value("--base")?),
            flag if flag.starts_with("--") => bail!("unknown option {flag}\n\n{USAGE}"),
            _ => out.pos.push(arg),
        }
    }
    Ok(out)
}

fn main() -> Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let result = runtime.block_on(run_command());
    // A permission question may leave a blocked read of stdin on a runtime thread, which a
    // plain drop would wait for forever.
    runtime.shutdown_background();
    result
}

async fn run_command() -> Result<()> {
    let mut raw = std::env::args().skip(1);
    let Some(command) = raw.next() else {
        println!("{USAGE}");
        return Ok(());
    };
    if matches!(command.as_str(), "help" | "--help" | "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let args = parse(raw)?;
    let dir = apex_core::platform::data_dir()?;
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let engine = Engine::open(EngineConfig {
        data_dir: dir,
        keychain: Arc::new(SystemKeychain::default()),
    })
    .await?;
    let result = dispatch(&engine, &command, args).await;
    engine.shutdown().await;
    result
}

async fn dispatch(engine: &Engine, command: &str, args: Args) -> Result<()> {
    let pos: Vec<&str> = args.pos.iter().map(String::as_str).collect();
    match (command, pos.as_slice()) {
        ("accounts", []) => list_accounts(engine).await,
        ("accounts", ["add", provider, name]) => add_account(engine, provider, name).await,
        ("projects", []) => list_projects(engine).await,
        ("projects", ["add", path]) => add_project(engine, path, args.trust).await,
        ("run", [project, prompt]) => run(engine, project, prompt, &args).await,
        ("resume", [thread]) => resume(engine, thread, None).await,
        ("resume", [thread, text]) => resume(engine, thread, Some(text)).await,
        ("threads", []) => list_threads(engine).await,
        ("task", [project, title]) => task(engine, project, title, "").await,
        ("task", [project, title, description]) => task(engine, project, title, description).await,
        ("approve", [thread]) => approve(engine, thread).await,
        ("program", [name, path]) => program(engine, name, path).await,
        _ => bail!("{USAGE}"),
    }
}

// ---------------------------------------------------------------- lookups

fn find<'a, T>(
    items: &'a [T],
    key: &str,
    id: impl Fn(&T) -> &str,
    name: impl Fn(&T) -> &str,
    what: &str,
) -> Result<&'a T> {
    if let Some(exact) = items.iter().find(|i| id(i) == key || name(i) == key) {
        return Ok(exact);
    }
    let mut starts = items.iter().filter(|i| id(i).starts_with(key));
    match (starts.next(), starts.next()) {
        (Some(one), None) => Ok(one),
        (Some(_), Some(_)) => bail!("{what} \"{key}\" matches more than one"),
        _ => bail!("no {what} \"{key}\""),
    }
}

async fn project_by(engine: &Engine, key: &str) -> Result<Project> {
    let snap = engine.snapshot().await?;
    find(&snap.projects, key, |p| &p.id.0, |p| &p.name, "project").cloned()
}

async fn thread_by(engine: &Engine, key: &str) -> Result<Thread> {
    let snap = engine.snapshot().await?;
    find(&snap.threads, key, |t| &t.id.0, |t| &t.title, "thread").cloned()
}

/// An account that can start an agent: connected, with its models read. Waits for the
/// background checks that the engine runs at start.
async fn usable_account(
    engine: &Engine,
    rx: &mut broadcast::Receiver<Event>,
    key: Option<&str>,
) -> Result<Account> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let snap = engine.snapshot().await?;
        let found = match key {
            Some(key) => Some(find(
                &snap.accounts,
                key,
                |a| &a.id.0,
                |a| &a.name,
                "account",
            )?),
            None => snap
                .accounts
                .iter()
                .find(|a| a.state == AccountState::Ready && !a.models.is_empty()),
        };
        if let Some(a) = found
            && a.state == AccountState::Ready
            && !a.models.is_empty()
        {
            return Ok(a.clone());
        }
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Ok(_)) | Ok(Err(broadcast::error::RecvError::Lagged(_))) => {}
            _ => bail!("no account is ready: connect one with `apex accounts add`"),
        }
    }
}

// --------------------------------------------------------------- listings

async fn list_accounts(engine: &Engine) -> Result<()> {
    for a in engine.snapshot().await?.accounts {
        println!(
            "{}  {:?}  {}  {:?}  {} slot(s)  models: {}",
            a.id,
            a.provider,
            a.name,
            a.state,
            a.slots,
            a.models
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    Ok(())
}

async fn add_account(engine: &Engine, provider: &str, name: &str) -> Result<()> {
    let provider = match provider {
        "claude" => Provider::Claude,
        "codex" => Provider::Codex,
        other => bail!("unknown provider {other}: use claude or codex"),
    };
    let mut rx = engine.subscribe();
    let account = engine
        .connect_account(provider, AccountKind::Subscription, name.to_owned(), None)
        .await?;
    println!("Finish the login in the program that just opened (Ctrl+C cancels).");
    let id = account.id.clone();
    // Created once: a signal that arrives between two turns of the loop is not lost.
    let signal = apex_core::platform::termination_signal();
    tokio::pin!(signal);
    loop {
        tokio::select! {
            _ = &mut signal => {
                engine.cancel_login(id.clone()).await?;
                bail!("login cancelled");
            }
            event = rx.recv() => match event {
                Ok(Event::Account { account }) if account.id == id => {
                    if account.state == AccountState::Ready {
                        println!("Connected: {} ({})", account.name, account.id);
                        return Ok(());
                    }
                }
                Ok(Event::AccountRemoved { account_id }) if account_id == id => {
                    bail!("the login did not finish and the account was removed");
                }
                Err(broadcast::error::RecvError::Closed) => bail!("the engine stopped"),
                _ => {}
            }
        }
    }
}

async fn list_projects(engine: &Engine) -> Result<()> {
    for p in engine.snapshot().await?.projects {
        let trust = if p.trusted { "trusted" } else { "not trusted" };
        println!("{}  {}  {}  {trust}", p.id, p.name, p.path.display());
    }
    Ok(())
}

async fn add_project(engine: &Engine, path: &str, trust: bool) -> Result<()> {
    let project = engine.add_project(PathBuf::from(path)).await?;
    if trust {
        engine.trust_project(project.id.clone()).await?;
    }
    println!("{}  {}", project.id, project.name);
    Ok(())
}

async fn list_threads(engine: &Engine) -> Result<()> {
    let mut threads = engine.snapshot().await?.threads;
    threads.sort_by_key(|t| t.created_at);
    for t in threads {
        let stage = t
            .stage
            .map(|s| format!("{s:?}"))
            .unwrap_or_else(|| "chat".into());
        println!("{}  {:?}  {stage}  {}", t.id, t.status, t.title);
    }
    Ok(())
}

async fn program(engine: &Engine, name: &str, path: &str) -> Result<()> {
    if !matches!(name, "claude" | "codex" | "git" | "gh") {
        bail!("unknown program {name}: use claude, codex, git or gh");
    }
    let mut settings = engine.snapshot().await?.settings;
    settings
        .program_paths
        .insert(name.to_owned(), PathBuf::from(path));
    engine.update_settings(settings).await?;
    println!("{name} -> {path}");
    Ok(())
}

// --------------------------------------------------------------- commands

/// What the flag says. The terminal asks by default: the settings' default is for the app.
fn permission(name: Option<&str>) -> Result<Permission> {
    Ok(match name {
        None | Some("ask") => Permission::Ask,
        Some("full") => Permission::Full,
        Some("auto") => Permission::AutoEdit,
        Some("chat") => Permission::ChatOnly,
        Some(other) => bail!("unknown permission {other}: use full, ask, auto or chat"),
    })
}

/// The current folder unless `--worktree` says otherwise: the terminal's default stays as it was.
fn workspace(args: &Args) -> Result<Workspace> {
    match (args.worktree, &args.branch, &args.base) {
        (false, branch, None) => Ok(Workspace::Current {
            branch: branch.clone(),
        }),
        (true, None, base) => Ok(Workspace::Worktree {
            base: base.as_deref().map(|b| match b.strip_prefix("origin/") {
                Some(name) => BaseRef::Remote {
                    name: name.to_owned(),
                },
                None => BaseRef::Local { name: b.to_owned() },
            }),
        }),
        (false, _, Some(_)) => bail!("--base needs --worktree"),
        (true, Some(_), _) => bail!("--branch and --worktree cannot be used together"),
    }
}

async fn run(engine: &Engine, project: &str, prompt: &str, args: &Args) -> Result<()> {
    let project = project_by(engine, project).await?;
    let mut rx = engine.subscribe();
    let account = usable_account(engine, &mut rx, args.account.as_deref()).await?;
    let model = match &args.model {
        Some(model) => model.clone(),
        None => account
            .models
            .first()
            .map(|m| m.id.clone())
            .context("the account has no models")?,
    };
    let thread = engine
        .create_thread(NewThread {
            project_id: project.id,
            selection: Selection {
                account_id: account.id,
                model,
                effort: args.effort.clone(),
            },
            permission: permission(args.permission.as_deref())?,
            text: prompt.to_owned(),
            workspace: workspace(args)?,
        })
        .await?;
    follow(engine, rx, thread.id).await
}

async fn resume(engine: &Engine, thread: &str, text: Option<&str>) -> Result<()> {
    let thread = thread_by(engine, thread).await?;
    let rx = engine.subscribe();
    match text {
        Some(text) => {
            engine
                .send_message(thread.id.clone(), text.to_owned())
                .await?
        }
        None => engine.resume_thread(thread.id.clone()).await?,
    }
    follow(engine, rx, thread.id).await
}

async fn task(engine: &Engine, project: &str, title: &str, description: &str) -> Result<()> {
    let project = project_by(engine, project).await?;
    let rx = engine.subscribe();
    let thread = engine
        .create_task(NewTask {
            project_id: project.id,
            title: title.to_owned(),
            description: description.to_owned(),
            stage_models: Default::default(),
            queue: true,
        })
        .await?;
    println!("task {}", thread.id);
    follow(engine, rx, thread.id).await
}

async fn approve(engine: &Engine, thread: &str) -> Result<()> {
    let thread = thread_by(engine, thread).await?;
    let rx = engine.subscribe();
    engine.approve_plan(thread.id.clone()).await?;
    follow(engine, rx, thread.id).await
}

// ----------------------------------------------------------------- follow

/// What of one thread has been printed already, so a repeated item prints only its news.
#[derive(Default)]
struct Printed {
    text: HashMap<ItemId, usize>,
    tools: HashSet<String>,
    seen: HashSet<ItemId>,
    last_note: Option<String>,
}

impl Printed {
    fn item(&mut self, item: &apex_core::model::Item, quiet: bool) -> Option<(ItemId, String)> {
        self.seen.insert(item.id.clone());
        match &item.body {
            ItemBody::Agent { text } => {
                let done = self.text.entry(item.id.clone()).or_insert(0);
                let news = text.get(*done..)?.to_owned();
                *done = text.len();
                (!news.is_empty()).then(|| (item.id.clone(), news))
            }
            ItemBody::Tools { calls } => {
                for call in calls {
                    if self.tools.insert(call.id.clone()) && !quiet {
                        println!("\n  [{:?}] {}", call.activity.kind, call.activity.target);
                    }
                }
                None
            }
            ItemBody::User { .. } | ItemBody::Plan { .. } | ItemBody::ApprovedAnyway => None,
            ItemBody::StageStart { stage, .. } => {
                if !quiet {
                    println!("\n== {stage:?}");
                }
                None
            }
            ItemBody::Error { message } => {
                if !quiet {
                    eprintln!("\nerror: {message}");
                }
                None
            }
            ItemBody::Permission { .. } => None,
        }
    }
}

fn print_text(text: &str) {
    use std::io::Write;
    let mut out = std::io::stdout();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

/// Prints one thread's agent as it works, asks permission questions on the terminal, and
/// returns when the thread needs the user or has ended. Ctrl+C stops the agent first.
async fn follow(engine: &Engine, mut rx: broadcast::Receiver<Event>, id: ThreadId) -> Result<()> {
    let mut printed = Printed::default();
    let mut stdin = BufReader::new(tokio::io::stdin()).lines();
    let mut stopping = false;
    // Created once: a signal that arrives between two turns of the loop is not lost.
    let signal = apex_core::platform::termination_signal();
    tokio::pin!(signal);
    catch_up(engine, &id, &mut printed, true).await?;
    let mut status = status_of(engine, &id).await?;
    // Events queued before the command took effect still show the old state ("needs you"):
    // only an end that follows a "running" event counts.
    let mut started = false;
    loop {
        if started && let Some(done) = finished(&status) {
            println!();
            return done;
        }
        tokio::select! {
            _ = &mut signal, if !stopping => {
                stopping = true;
                println!("\nStopping the agent...");
                engine.stop_thread(id.clone()).await?;
            }
            event = rx.recv() => match event {
                Ok(Event::TextDelta { thread_id, item_id, text }) if thread_id == id => {
                    *printed.text.entry(item_id).or_insert(0) += text.len();
                    print_text(&text);
                }
                Ok(Event::Item { item }) if item.thread_id == id => {
                    if let Some((_, news)) = printed.item(&item, false) {
                        print_text(&news);
                    }
                    if let ItemBody::Permission { request } = &item.body
                        && request.decision.is_none()
                    {
                        // `stopping` is checked first: the signal future must not be polled
                        // again once it has completed.
                        if !stopping {
                            let answer = ask(&mut stdin, &mut signal, &request.activity.target, &request.detail).await?;
                            match answer {
                                Answer::Decision(decision) => {
                                    engine.answer_permission(id.clone(), request.id.clone(), decision).await?;
                                }
                                Answer::Signal => {
                                    stopping = true;
                                    println!("\nStopping the agent...");
                                    engine.stop_thread(id.clone()).await?;
                                }
                            }
                        }
                    }
                }
                Ok(Event::Thread { thread }) if thread.id == id => {
                    announce(&thread, &mut printed);
                    status = (thread.status, thread.note.clone());
                    started |= matches!(status.0, Status::Running | Status::Queued);
                }
                Ok(Event::ThreadRemoved { thread_id }) if thread_id == id => {
                    bail!("the thread was deleted");
                }
                Ok(_) => {}
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    catch_up(engine, &id, &mut printed, false).await?;
                    status = status_of(engine, &id).await?;
                    started |= matches!(status.0, Status::Running | Status::Queued);
                }
                Err(broadcast::error::RecvError::Closed) => bail!("the engine stopped"),
            }
        }
    }
}

async fn status_of(engine: &Engine, id: &ThreadId) -> Result<(Status, Note)> {
    let snap = engine.snapshot().await?;
    let thread = snap
        .threads
        .iter()
        .find(|t| &t.id == id)
        .context("the thread is gone")?;
    Ok((thread.status, thread.note.clone()))
}

/// Reads what the events did not carry: the start, or what a lagging receiver lost.
async fn catch_up(
    engine: &Engine,
    id: &ThreadId,
    printed: &mut Printed,
    quiet: bool,
) -> Result<()> {
    let mut items = engine.thread_items(id.clone(), None, 1000).await?;
    items.sort_by_key(|i| i.seq);
    for item in items {
        if !printed.seen.contains(&item.id)
            && matches!(item.body, ItemBody::User { .. } | ItemBody::Plan { .. })
        {
            printed.seen.insert(item.id.clone());
            continue;
        }
        if let Some((_, news)) = printed.item(&item, quiet)
            && !quiet
        {
            print_text(&news);
        }
    }
    Ok(())
}

fn announce(thread: &Thread, printed: &mut Printed) {
    let line = match &thread.note {
        Note::InQueue { position } => format!("in the queue, position {position}"),
        Note::WaitingAccount { account_id, .. } => format!("waiting for account {account_id}"),
        Note::PlanReady => "the plan is ready: run `apex approve`".to_owned(),
        Note::TooManyRounds { rounds } => format!("review returned the task {rounds} times"),
        Note::ReturnedByReview { round } => format!("review returned the task (round {round})"),
        Note::PrOpen { number } => format!("pull request #{number} is open"),
        Note::Interrupted => "interrupted".to_owned(),
        Note::Failed { message } => format!("failed: {message}"),
        _ => return,
    };
    if printed.last_note.as_deref() != Some(line.as_str()) {
        println!("\n-- {line}");
        printed.last_note = Some(line);
    }
}

/// `Some` when the thread needs the user or is over.
fn finished(status: &(Status, Note)) -> Option<Result<()>> {
    match status {
        (Status::Failed, Note::Failed { message }) => Some(Err(anyhow!("failed: {message}"))),
        (Status::Failed, _) => Some(Err(anyhow!("failed"))),
        (Status::Done, _) => Some(Ok(())),
        (Status::NeedsYou, Note::WaitingPermission) => None,
        (Status::NeedsYou, _) => Some(Ok(())),
        (Status::Running | Status::Queued, _) => None,
    }
}

enum Answer {
    Decision(PermissionDecision),
    /// A termination signal came while the question was open.
    Signal,
}

/// Reads the answer on stdin while still listening for the termination signal, which would
/// otherwise go unheard: tokio's handler replaced the default one.
async fn ask(
    stdin: &mut tokio::io::Lines<BufReader<tokio::io::Stdin>>,
    signal: &mut (impl std::future::Future<Output = ()> + Unpin),
    what: &str,
    detail: &str,
) -> Result<Answer> {
    println!(
        "\nThe agent asks to: {what}\n{detail}\n[y] allow  [s] allow for this session  [n] deny"
    );
    loop {
        let line = tokio::select! {
            _ = &mut *signal => return Ok(Answer::Signal),
            line = stdin.next_line() => line?,
        };
        let Some(line) = line else {
            return Ok(Answer::Decision(PermissionDecision::Deny));
        };
        let decision = match line.trim() {
            "y" | "yes" => PermissionDecision::Allow,
            "s" => PermissionDecision::AllowForSession,
            "n" | "no" => PermissionDecision::Deny,
            _ => {
                println!("Answer y, s or n.");
                continue;
            }
        };
        return Ok(Answer::Decision(decision));
    }
}
