//! Types shared by the engine, the storage and every front end.
//!
//! The UI renders these as they are, so nothing here carries translated text.
//! `cargo test -p apex-core export_bindings` regenerates the TypeScript side.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Unix time in milliseconds.
pub type Millis = i64;

macro_rules! id {
    ($($name:ident),+) => {$(
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[cfg_attr(test, derive(ts_rs::TS), ts(export))]
        pub struct $name(pub String);

        impl $name {
            pub fn generate() -> Self {
                Self(uuid::Uuid::new_v4().to_string())
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }
    )+};
}

id!(
    ProjectId, AccountId, ThreadId, ItemId, RequestId, TerminalId
);

/// Derives used by every type that crosses to the UI.
macro_rules! wire {
    ($($(#[$meta:meta])* $vis:vis $kind:ident $name:ident $body:tt)+) => {$(
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(test, derive(ts_rs::TS), ts(export))]
        $(#[$meta])*
        $vis $kind $name $body
    )+};
}

/// One login of a provider. `name` is the nickname the user gave it.
///
/// `email` is private: `Debug` hides it, so a log line that prints an account is safe, and
/// the data export blanks it. Rows saved before these fields existed still load.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: AccountId,
    pub provider: Provider,
    pub kind: AccountKind,
    pub name: String,
    /// How many agents may run at the same time (1 to 8).
    pub slots: u8,
    pub in_use: u8,
    pub state: AccountState,
    pub models: Vec<ModelInfo>,
    /// Who is logged in, as the official program says. Null for an API key.
    #[serde(default)]
    pub email: Option<String>,
    /// The provider's own word for the plan ("pro", "max", "plus"). Shown as received.
    #[serde(default)]
    pub plan: Option<String>,
    /// Null means no color.
    #[serde(default)]
    pub color: Option<AccountColor>,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("id", &self.id)
            .field("provider", &self.provider)
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("slots", &self.slots)
            .field("in_use", &self.in_use)
            .field("state", &self.state)
            .field("models", &self.models)
            .field("email", &self.email.as_ref().map(|_| "***"))
            .field("plan", &self.plan)
            .field("color", &self.color)
            .finish()
    }
}

/// A sign-in link. It can carry a one-time code, so `Debug` hides it; it is only ever sent
/// to the front end as an event and never saved or logged.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, type = "string"))]
pub struct LoginUrl(String);

// By hand, as a plain string on the wire (`serde(transparent)` is not understood by ts-rs).
impl Serialize for LoginUrl {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for LoginUrl {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Self::parse(&text).ok_or_else(|| serde::de::Error::custom("not an http(s) link"))
    }
}

impl LoginUrl {
    /// Only `http` and `https` links are links: anything else a program prints is dropped.
    pub fn parse(url: &str) -> Option<Self> {
        let ok = url.starts_with("https://") || url.starts_with("http://");
        let long_enough = url.len() > "https://".len();
        (ok && long_enough && !url.contains(char::is_control)).then(|| Self(url.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for LoginUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LoginUrl(***)")
    }
}

wire! {
    // ---------------------------------------------------------------- accounts

    #[derive(Copy, Eq, Hash, PartialOrd, Ord)]
    #[serde(rename_all = "snake_case")]
    pub enum Provider { Claude, Codex }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum AccountKind {
        /// Login done by the official program.
        Subscription,
        /// Key kept in the OS keychain.
        ApiKey,
    }

    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum AccountState {
        /// Login not finished yet.
        Disconnected,
        Ready,
        /// Usage limit reached. `resets_at` is null when the provider does not say.
        Limited { #[cfg_attr(test, ts(type = "number | null"))] resets_at: Option<Millis> },
        /// The API key is not in the keychain and must be typed again.
        KeyMissing,
    }

    /// Colors an account can be marked with, so several of one provider can be told apart.
    #[derive(Copy, Eq, Hash, PartialOrd, Ord)]
    #[serde(rename_all = "snake_case")]
    pub enum AccountColor { Red, Orange, Yellow, Green, Teal, Blue, Purple, Pink }

    /// Why a login that nobody cancelled ended without a working account.
    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum LoginFailure {
        /// Nobody finished it in time.
        TimedOut,
        /// The official program is not installed or was not found.
        ProgramMissing,
        /// The program ended and the account is still not logged in: the sign-in was
        /// refused, by the user or by the provider.
        Refused,
        /// Anything else: the program did not start, or its answer made no sense.
        Failed,
    }

    #[serde(rename_all = "camelCase")]
    pub struct ModelInfo {
        pub id: String,
        pub name: String,
        pub description: String,
        /// Reasoning levels in the provider's own order and spelling.
        pub efforts: Vec<String>,
        pub default_effort: Option<String>,
    }

    /// Account, model and reasoning level: what one agent run uses.
    #[derive(Eq)]
    #[serde(rename_all = "camelCase")]
    pub struct Selection {
        pub account_id: AccountId,
        pub model: String,
        pub effort: Option<String>,
    }

    // ---------------------------------------------------------------- projects

    #[serde(rename_all = "camelCase")]
    pub struct Project {
        pub id: ProjectId,
        pub name: String,
        pub path: PathBuf,
        /// Agents never start in a project the user has not trusted.
        pub trusted: bool,
        /// Null means every account is allowed.
        pub allowed_accounts: Option<Vec<AccountId>>,
    }

    // ----------------------------------------------------------------- threads

    #[derive(Copy, Eq, Hash, PartialOrd, Ord)]
    #[serde(rename_all = "snake_case")]
    pub enum Stage { Backlog, Todo, Searching, Planning, Implementation, Review, Done }

    /// Stages that run an agent.
    #[derive(Copy, Eq, Hash, PartialOrd, Ord)]
    #[serde(rename_all = "snake_case")]
    pub enum AgentStage { Searching, Planning, Implementation, Review }

    #[derive(Copy, Eq, Hash)]
    #[serde(rename_all = "snake_case")]
    pub enum Status { Running, NeedsYou, Queued, Done, Failed }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum Permission {
        /// "Acesso total": the core answers every request that reaches it with Allow, except
        /// the ones that push or talk to GitHub. The default of new threads and tasks.
        Full,
        /// "Pergunta antes de editar".
        Ask,
        /// "Edita sem perguntar". Valid for one thread, never a default.
        AutoEdit,
        /// "Só conversa": read-only tools.
        ChatOnly,
    }

    /// What a repository lacks before a task can run in it.
    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum Missing {
        /// The repository has no commit yet.
        Commit,
        /// It has no remote to push the task's branch to.
        Remote,
        /// The `gh` program was not found, so no pull request can be opened.
        Gh,
    }

    /// The short line under a thread title. The UI translates it.
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum Note {
        None,
        /// New thread waiting for the first message.
        WriteFirstMessage,
        Starting,
        /// What the agent is doing now.
        Working { activity: Option<Activity> },
        WaitingPermission,
        PlanReady,
        Answered,
        StoppedByUser,
        /// The app closed while the agent was running.
        Interrupted,
        InQueue { position: u32 },
        WaitingAccount { account_id: AccountId, #[cfg_attr(test, ts(type = "number | null"))] resets_at: Option<Millis> },
        /// Review returned the task too many times.
        TooManyRounds { rounds: u32 },
        ReturnedByReview { round: u32 },
        PrOpen { number: u32 },
        PrMerged { number: u32 },
        /// The task waits before its first stage: the repository lacks something it needs.
        NotReady { missing: Missing },
        /// The worktree was kept because it has uncommitted changes.
        WorktreeKept { path: PathBuf },
        Failed { message: String },
    }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum ActivityKind { Read, Search, Edit, Command, Web, Think, Other }

    #[serde(rename_all = "camelCase")]
    pub struct Activity {
        pub kind: ActivityKind,
        /// File name, command or query, already shortened.
        pub target: String,
    }

    /// A loose conversation, or a task on the board when `stage` is set.
    #[serde(rename_all = "camelCase")]
    pub struct Thread {
        pub id: ThreadId,
        pub project_id: ProjectId,
        pub title: String,
        pub description: String,
        pub status: Status,
        pub note: Note,
        pub selection: Selection,
        pub permission: Permission,
        pub stage: Option<Stage>,
        /// Order inside the stage column.
        pub position: f64,
        pub branch: Option<String>,
        pub worktree: Option<PathBuf>,
        /// The branch the worktree started from, which is what its commits are counted from.
        /// Null for a thread without a worktree and for a task made before this was recorded:
        /// those are compared with the local default branch, as they always were.
        #[serde(default)]
        pub base: Option<BaseRef>,
        /// Models chosen only for this task; other stages use the project's.
        pub stage_models: BTreeMap<AgentStage, Selection>,
        pub review_rounds: u32,
        pub plan: Option<Plan>,
        pub research: Option<String>,
        /// What the last Review said. Null before the first review and after the task went
        /// back to a stage before it. Threads saved before this existed load without it.
        #[serde(default)]
        pub review: Option<ReviewReport>,
        pub pr: Option<PullRequest>,
        #[cfg_attr(test, ts(type = "number"))]
        pub created_at: Millis,
        #[cfg_attr(test, ts(type = "number"))]
        pub updated_at: Millis,
    }

    #[serde(rename_all = "camelCase")]
    pub struct Plan {
        pub steps: Vec<String>,
        pub files: Vec<String>,
        pub tests: Vec<String>,
    }

    /// The verdict of a Review, kept apart from the text the next stage reads: the manual
    /// checks are for the user and never go to an agent.
    #[serde(rename_all = "camelCase")]
    pub struct ReviewReport {
        pub verdict: ReviewVerdict,
        pub summary: String,
        /// What is wrong with the change; empty when it was approved.
        pub problems: Vec<String>,
        /// What the review could not verify in its sandbox and only the user can check
        /// (their credentials, real services, a full environment). Never a reason to reject.
        pub manual_checks: Vec<String>,
    }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum ReviewVerdict {
        Approved,
        Rejected,
        /// Rejected, and the user took the task on after too many rounds.
        ApprovedAnyway,
    }

    // ----------------------------------------------------- conversation items

    #[serde(rename_all = "camelCase")]
    pub struct Item {
        pub id: ItemId,
        pub thread_id: ThreadId,
        /// Grows by one per thread. Pages are read by this number.
        #[cfg_attr(test, ts(type = "number"))]
        pub seq: i64,
        #[cfg_attr(test, ts(type = "number"))]
        pub created_at: Millis,
        pub body: ItemBody,
    }

    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum ItemBody {
        User { text: String },
        Agent { text: String },
        /// Consecutive tool calls grouped in one card.
        Tools { calls: Vec<ToolCall> },
        Plan { plan: Plan },
        Permission { request: PermissionRequest },
        /// A new stage started in a new session.
        StageStart { stage: AgentStage, selection: Selection },
        /// The user took the task on although Review did not approve it.
        ApprovedAnyway,
        Error { message: String },
    }

    #[serde(rename_all = "camelCase")]
    pub struct ToolCall {
        /// Id given by the provider.
        pub id: String,
        pub activity: Activity,
        pub status: ToolStatus,
        pub added: Option<u32>,
        pub removed: Option<u32>,
    }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum ToolStatus { Running, Done, Failed }

    #[serde(rename_all = "camelCase")]
    pub struct PermissionRequest {
        pub id: RequestId,
        pub activity: Activity,
        /// Full command or a summary of the change.
        pub detail: String,
        /// Null while the user has not answered.
        pub decision: Option<PermissionDecision>,
    }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum PermissionDecision { Allow, AllowForSession, Deny }

    // ------------------------------------------------------------ git and PRs

    #[serde(rename_all = "camelCase")]
    pub struct GitStatus {
        pub branch: String,
        pub files: Vec<ChangedFile>,
    }

    #[serde(rename_all = "camelCase")]
    pub struct ChangedFile {
        /// Relative to the repository root, with forward slashes.
        pub path: String,
        pub change: ChangeKind,
        pub added: u32,
        pub removed: u32,
    }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum ChangeKind { Added, Modified, Deleted, Renamed }

    #[serde(rename_all = "camelCase")]
    pub struct FileDiff {
        pub path: String,
        pub binary: bool,
        pub lines: Vec<DiffLine>,
        /// The diff was cut because it is too long.
        pub truncated: bool,
    }

    #[serde(rename_all = "camelCase")]
    pub struct DiffLine {
        pub kind: DiffLineKind,
        pub text: String,
    }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum DiffLineKind { Context, Added, Removed, Hunk }

    #[serde(rename_all = "camelCase")]
    pub struct DirEntry {
        pub name: String,
        pub path: String,
        pub is_dir: bool,
        pub change: Option<ChangeKind>,
    }

    #[serde(rename_all = "camelCase")]
    pub struct PullRequest {
        pub number: u32,
        pub url: String,
        pub title: String,
        pub base: String,
        pub state: PrState,
        pub checks: Vec<PrCheck>,
        pub files: Vec<ChangedFile>,
        /// Who reviewed, from the Review stage.
        pub reviewed_by: Option<Provider>,
        pub review_summary: Option<String>,
        #[cfg_attr(test, ts(type = "number"))]
        pub opened_at: Millis,
    }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum PrState { Draft, Open, Merged, Closed }

    #[serde(rename_all = "camelCase")]
    pub struct PrCheck {
        pub name: String,
        pub state: CheckState,
        pub seconds: Option<u32>,
    }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum CheckState { Pending, Passed, Failed, Skipped }

    // --------------------------------------------------------------- branches

    /// A branch a worktree starts from. The name is the branch's own, without `origin/`.
    #[derive(Eq, Hash)]
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum BaseRef {
        /// `refs/heads/<name>` of the project.
        Local { name: String },
        /// `refs/remotes/origin/<name>`, updated from the remote before the worktree is made.
        Remote { name: String },
    }

    /// Where a new thread works.
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum Workspace {
        /// The project folder. `branch` is switched to first when it is not the checked-out
        /// one; null leaves the folder as it is.
        Current { branch: Option<String> },
        /// A new worktree and branch. `base` null takes what the settings say.
        Worktree { base: Option<BaseRef> },
    }

    /// Where new threads work unless the user picks otherwise.
    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum WorkspaceMode { Current, Worktree }

    /// Which branch new worktrees (threads and board tasks) start from by default.
    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum WorktreeBase {
        /// `origin/<default>`, fetched first. A project with no `origin` uses the local one.
        RemoteDefault,
        /// The local default branch, as it is.
        LocalDefault,
    }

    /// A local branch.
    #[serde(rename_all = "camelCase")]
    pub struct Branch {
        pub name: String,
        /// The worktree that has it checked out when that is not the project folder: git cannot
        /// switch to it.
        pub in_use: Option<PathBuf>,
    }

    /// What the new-thread bar offers. Read from the repository only: no network.
    #[serde(rename_all = "camelCase")]
    pub struct Branches {
        /// False when the project folder is not a git repository: only the folder is offered.
        pub is_repo: bool,
        /// False in a repository with no commit yet: no worktree can start from nothing.
        pub has_commits: bool,
        /// The checked-out branch. Null on a detached HEAD.
        pub current: Option<String>,
        pub detached: bool,
        /// `origin/HEAD` when known, else the name found locally. Null without commits.
        pub default: Option<String>,
        /// The project has a remote called `origin`.
        pub has_remote: bool,
        /// Most recent commit first.
        pub local: Vec<Branch>,
        /// Branches of `origin` as last fetched, most recent commit first.
        pub remote: Vec<String>,
        /// There are more branches than the lists hold.
        pub truncated: bool,
    }

    // ---------------------------------------------------------------- settings

    #[serde(rename_all = "camelCase", default)]
    pub struct Settings {
        pub theme: Theme,
        pub language: Language,
        pub text_size: TextSize,
        pub code_font: CodeFont,
        pub notify: bool,
        pub keep_done: KeepDone,
        /// Sidebar of the threads screen.
        pub group_by: GroupBy,
        pub card_fields: Vec<CardField>,
        /// Paths typed by the user when a program is not found: claude, codex, git, gh.
        pub program_paths: BTreeMap<String, PathBuf>,
        /// What new threads and board tasks start with. Saved threads keep their own.
        pub default_permission: Permission,
        /// Where a new thread starts: the project folder or a worktree.
        pub new_thread_workspace: WorkspaceMode,
        /// What a new worktree starts from. Board tasks follow it too.
        pub worktree_base: WorktreeBase,
    }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum Theme { Light, Dark, System }

    #[derive(Copy, Eq)]
    pub enum Language {
        #[serde(rename = "system")] System,
        #[serde(rename = "en")] En,
        #[serde(rename = "pt-BR")] PtBr,
    }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum TextSize { Small, Normal, Large }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum CodeFont { GeistMono, System }

    #[derive(Copy, Eq)]
    pub enum KeepDone {
        #[serde(rename = "forever")] Forever,
        #[serde(rename = "days90")] Days90,
        #[serde(rename = "days30")] Days30,
    }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum GroupBy { Project, Status }

    #[derive(Copy, Eq)]
    #[serde(rename_all = "snake_case")]
    pub enum CardField { Model, Account, Branch, Worktree }

    /// Rules of the board. One default set, optionally replaced per project.
    #[serde(rename_all = "camelCase")]
    pub struct BoardConfig {
        pub stages: BTreeMap<AgentStage, StageConfig>,
        pub approve_plan: bool,
        pub max_rounds: u32,
        pub draft_pr: bool,
    }

    #[serde(rename_all = "camelCase")]
    pub struct StageConfig {
        pub selection: Selection,
        /// Null means wait for the main account.
        pub reserve: Option<Selection>,
    }

    // --------------------------------------------------------- calls and events

    /// Everything the UI needs to draw its first frame.
    #[serde(rename_all = "camelCase")]
    pub struct Snapshot {
        pub projects: Vec<Project>,
        pub accounts: Vec<Account>,
        pub threads: Vec<Thread>,
        pub settings: Settings,
        /// Null until at least one account is connected.
        pub board: Option<BoardConfig>,
        pub project_boards: BTreeMap<ProjectId, BoardConfig>,
        pub programs: Vec<ProgramStatus>,
    }

    /// One of claude, codex, git, gh.
    #[serde(rename_all = "camelCase")]
    pub struct ProgramStatus {
        pub name: String,
        pub path: Option<PathBuf>,
        pub version: Option<String>,
    }

    /// How much of a subscription is used, as the provider's own program says. No windows
    /// means the provider does not say (an older program, or a plan with no limits).
    #[serde(rename_all = "camelCase")]
    pub struct AccountUsage {
        pub windows: Vec<UsageWindow>,
        #[cfg_attr(test, ts(type = "number"))]
        pub read_at: Millis,
    }

    #[serde(rename_all = "camelCase")]
    pub struct UsageWindow {
        pub kind: UsageKind,
        /// 0 to 100.
        pub used_percent: f64,
        /// When the window starts again. Null when the provider does not say.
        #[cfg_attr(test, ts(type = "number | null"))]
        pub resets_at: Option<Millis>,
    }

    /// Which limit a window is. There is no daily one: the short window is the 5 hours.
    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum UsageKind {
        FiveHours,
        Week,
        /// The weekly limit of one model family. `name` is the provider's own display name.
        WeekOfModel { name: String },
    }

    /// The versions a program update found, as `--version` printed them.
    #[serde(rename_all = "camelCase")]
    pub struct ProgramUpdate {
        pub before: Option<String>,
        pub after: Option<String>,
    }

    #[serde(rename_all = "camelCase")]
    pub struct NewThread {
        pub project_id: ProjectId,
        pub selection: Selection,
        pub permission: Permission,
        pub text: String,
        pub workspace: Workspace,
    }

    #[serde(rename_all = "camelCase")]
    pub struct NewTask {
        pub project_id: ProjectId,
        pub title: String,
        pub description: String,
        pub stage_models: BTreeMap<AgentStage, Selection>,
        /// False keeps the task in the backlog.
        pub queue: bool,
    }

    #[serde(rename_all = "camelCase")]
    pub struct DataUsage {
        #[cfg_attr(test, ts(type = "number"))]
        pub conversations: u64,
        #[cfg_attr(test, ts(type = "number"))]
        pub logs: u64,
        /// Worktrees of merged tasks, safe to remove.
        #[cfg_attr(test, ts(type = "number"))]
        pub merged_worktrees: u64,
    }

    #[serde(tag = "type", rename_all = "snake_case")]
    pub enum Event {
        Project { project: Project },
        ProjectRemoved { project_id: ProjectId },
        Account { account: Account },
        AccountRemoved { account_id: AccountId },
        /// The login of an account waits for the user. Held in memory by the UI, for people
        /// whose browser did not open. Never saved or logged: it can carry a one-time code.
        LoginLink { account_id: AccountId, url: LoginUrl },
        /// A login nobody cancelled ended without a working account. A new account is gone
        /// by now, so what the UI shows comes from here.
        LoginFailed { account_id: AccountId, provider: Provider, name: String, reason: LoginFailure },
        Thread { thread: Box<Thread> },
        ThreadRemoved { thread_id: ThreadId },
        /// New item, or new state of one already sent.
        Item { item: Item },
        /// Text added to the end of an `Agent` item. Sent at most every 100 ms.
        TextDelta { thread_id: ThreadId, item_id: ItemId, text: String },
        /// Files changed on disk in the open thread's folder.
        FilesChanged { thread_id: ThreadId },
        TerminalOutput { terminal_id: TerminalId, data: String },
        TerminalClosed { terminal_id: TerminalId },
        /// Settings, board rules or program paths changed: read the snapshot again.
        Reload,
    }
}

impl BaseRef {
    /// The full ref git resolves it by.
    pub fn git_ref(&self) -> String {
        match self {
            Self::Local { name } => format!("refs/heads/{name}"),
            Self::Remote { name } => format!("refs/remotes/origin/{name}"),
        }
    }

    /// As people write it: `main`, `origin/main`.
    pub fn label(&self) -> String {
        match self {
            Self::Local { name } => name.clone(),
            Self::Remote { name } => format!("origin/{name}"),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Local { name } | Self::Remote { name } => name,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            language: Language::System,
            text_size: TextSize::Normal,
            code_font: CodeFont::GeistMono,
            notify: true,
            keep_done: KeepDone::Forever,
            group_by: GroupBy::Project,
            card_fields: Vec::new(),
            program_paths: BTreeMap::new(),
            default_permission: Permission::Full,
            new_thread_workspace: WorkspaceMode::Current,
            worktree_base: WorktreeBase::RemoteDefault,
        }
    }
}

impl AgentStage {
    /// Searching and Planning can never change a file.
    pub fn read_only(self) -> bool {
        matches!(self, Self::Searching | Self::Planning)
    }
}

impl From<AgentStage> for Stage {
    fn from(stage: AgentStage) -> Self {
        match stage {
            AgentStage::Searching => Self::Searching,
            AgentStage::Planning => Self::Planning,
            AgentStage::Implementation => Self::Implementation,
            AgentStage::Review => Self::Review,
        }
    }
}
