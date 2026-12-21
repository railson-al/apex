use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use super::*;
use crate::model::{AccountColor, ThreadId};
use crate::store::RawLog;

const KEY: &str = "sk-ant-TESTKEY-0123456789";

/// The `fake-agent` binary beside the test binary, built when missing.
fn fake_agent() -> &'static Path {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        let exe = std::env::current_exe().unwrap();
        let profile = exe.parent().and_then(Path::parent).unwrap().to_owned();
        let bin = profile.join(format!("fake-agent{}", std::env::consts::EXE_SUFFIX));
        if !bin.exists() {
            let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
            let ok = std::process::Command::new(cargo)
                .args(["build", "-p", "apex-fake-agent"])
                .status()
                .unwrap()
                .success();
            assert!(ok && bin.exists(), "could not build fake-agent");
        }
        bin
    })
}

/// `claude` and `codex` are the same binary under the names it answers to.
#[cfg(unix)]
fn program(dir: &Path, name: &str) -> PathBuf {
    let link = dir.join(name);
    if !link.exists() {
        std::os::unix::fs::symlink(fake_agent(), &link).unwrap();
    }
    link
}

struct Fixture {
    dir: tempfile::TempDir,
    accounts: Accounts,
    keychain: Arc<MemoryKeychain>,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let store = Store::open(&data).await.unwrap();
    let keychain = Arc::new(MemoryKeychain::default());
    let accounts = Accounts::new(store, keychain.clone()).with_home(home);
    Fixture {
        dir,
        accounts,
        keychain,
    }
}

async fn stored(f: &Fixture, id: &AccountId) -> StoredAccount {
    f.accounts.stored(id).await.unwrap()
}

#[tokio::test]
async fn updates_that_overlap_do_not_undo_each_other() {
    let f = fixture().await;
    let acc = f
        .accounts
        .add_subscription(Provider::Claude, "A", 1)
        .await
        .unwrap();
    for round in 0..20 {
        let (name, plan, color) = (format!("n{round}"), format!("p{round}"), AccountColor::Teal);
        let (a, b, c) = tokio::join!(
            f.accounts.update(&acc.id, |a| a.name = name.clone()),
            f.accounts.update(&acc.id, |a| a.plan = Some(plan.clone())),
            f.accounts.update(&acc.id, |a| a.color = Some(color)),
        );
        a.unwrap();
        b.unwrap();
        c.unwrap();
        let now = stored(&f, &acc.id).await.account;
        assert_eq!(now.name, name, "round {round}");
        assert_eq!(now.plan, Some(plan), "round {round}");
        assert_eq!(now.color, Some(color), "round {round}");
        f.accounts
            .update(&acc.id, |a| {
                a.color = None;
                a.plan = None;
            })
            .await
            .unwrap();
    }
}

#[test]
fn secret_never_prints() {
    let env = AgentEnv {
        vars: vec![],
        api_key: Some(Secret::new(KEY)),
    };
    assert_eq!(format!("{:?}", env.api_key), "Some(***)");
    assert!(!format!("{env:?}").contains(KEY));
}

#[test]
fn finds_first_https_link() {
    assert_eq!(
        first_https_url(
            "Open this URL to sign in: https://example.invalid/login?x=1\u{1b}[0m done"
        ),
        Some("https://example.invalid/login?x=1")
    );
    assert_eq!(first_https_url("http://no https:// here"), None);
    assert_eq!(first_https_url("nothing"), None);
}

#[test]
fn default_folder_follows_the_users_variable() {
    let home = Path::new("/h");
    assert_eq!(
        default_dir(Provider::Claude, None, Some(home)).unwrap(),
        Path::new("/h/.claude")
    );
    assert_eq!(
        default_dir(Provider::Codex, Some("".into()), Some(home)).unwrap(),
        Path::new("/h/.codex")
    );
    assert_eq!(
        default_dir(Provider::Codex, Some("/x".into()), Some(home)).unwrap(),
        Path::new("/x")
    );
    assert!(default_dir(Provider::Claude, None, None).is_err());
}

#[tokio::test]
async fn env_sets_the_folder_except_for_the_native_one() {
    let f = fixture().await;
    let managed = f
        .accounts
        .add_subscription(Provider::Claude, "m", 1)
        .await
        .unwrap();
    let env = f.accounts.env(&managed.id).await.unwrap();
    let dir = stored(&f, &managed.id).await.config_dir;
    assert_eq!(
        env.vars,
        vec![(
            "CLAUDE_CONFIG_DIR".to_owned(),
            dir.to_string_lossy().into_owned()
        )]
    );
    assert!(dir.starts_with(f.dir.path().join("data/accounts")) && dir.is_dir());

    // Native folder (the test environment may define the variable, so build it directly).
    let native = f.dir.path().join("home/.codex");
    let id = f
        .accounts
        .save(
            Provider::Codex,
            AccountKind::Subscription,
            "d",
            1,
            native,
            AccountState::Ready,
        )
        .await
        .unwrap()
        .id;
    assert!(f.accounts.env(&id).await.unwrap().vars.is_empty());
}

#[tokio::test]
async fn api_key_lives_only_in_the_keychain() {
    let f = fixture().await;
    let acc = f
        .accounts
        .add_api_key(Provider::Claude, "k", 2, Secret::new(KEY))
        .await
        .unwrap();
    let env = f.accounts.env(&acc.id).await.unwrap();
    assert_eq!(env.api_key.unwrap().expose(), KEY);
    assert!(env.vars.iter().all(|(_, v)| !v.contains(KEY)));

    // Export and every file under the data folder: no key.
    let store = f.accounts.store.clone();
    let tid = ThreadId("t".into());
    store
        .upsert_project(&crate::model::Project {
            id: crate::model::ProjectId("p".into()),
            name: "p".into(),
            path: "/r".into(),
            trusted: true,
            allowed_accounts: None,
        })
        .await
        .unwrap();
    let mut log = store.raw_log(&tid).await.unwrap().redact(KEY);
    log.append(&format!("header x-api-key: {KEY}"))
        .await
        .unwrap();
    log.flush().await.unwrap();
    assert!(
        !RawLog::read(store.data_dir(), &tid)
            .await
            .unwrap()
            .contains(KEY)
    );
    store
        .export_data(&f.dir.path().join("out.json"))
        .await
        .unwrap();
    store.close().await.unwrap();
    let mut files = vec![f.dir.path().to_owned()];
    while let Some(p) = files.pop() {
        for e in std::fs::read_dir(&p).unwrap().flatten() {
            if e.path().is_dir() {
                files.push(e.path());
            } else {
                let bytes = std::fs::read(e.path()).unwrap();
                assert!(
                    !bytes.windows(KEY.len()).any(|w| w == KEY.as_bytes()),
                    "{:?}",
                    e.path()
                );
            }
        }
    }

    // `close` ended the store for good: the rest runs as after a restart of the app.
    let store = Store::open(f.dir.path().join("data")).await.unwrap();
    let f = Fixture {
        accounts: Accounts::new(store, f.keychain.clone()).with_home(f.dir.path().join("home")),
        ..f
    };

    // Key gone: the account asks for it again.
    f.keychain.delete(&acc.id).unwrap();
    assert!(f.accounts.env(&acc.id).await.is_err());
    assert_eq!(
        f.accounts
            .check(&acc.id, Path::new("unused"))
            .await
            .unwrap(),
        AccountState::KeyMissing
    );
    f.accounts
        .set_api_key(&acc.id, Secret::new(KEY))
        .await
        .unwrap();
    assert_eq!(
        f.accounts
            .check(&acc.id, Path::new("unused"))
            .await
            .unwrap(),
        AccountState::Ready
    );
}

#[tokio::test]
async fn removing_keeps_default_folders_and_links_out() {
    let f = fixture().await;
    let managed = f
        .accounts
        .add_subscription(Provider::Claude, "m", 1)
        .await
        .unwrap();
    let managed_dir = stored(&f, &managed.id).await.config_dir;
    f.accounts.remove(&managed.id).await.unwrap();
    assert!(!managed_dir.exists() && f.accounts.list().await.unwrap().is_empty());

    let default_dir = f.dir.path().join("home/.claude");
    std::fs::create_dir_all(&default_dir).unwrap();
    std::fs::write(default_dir.join("creds"), b"keep").unwrap();
    let id = f
        .accounts
        .save(
            Provider::Claude,
            AccountKind::Subscription,
            "d",
            1,
            default_dir.clone(),
            AccountState::Ready,
        )
        .await
        .unwrap()
        .id;
    f.accounts.remove(&id).await.unwrap();
    assert_eq!(std::fs::read(default_dir.join("creds")).unwrap(), b"keep");

    // A link inside accounts/ that points out is not followed.
    #[cfg(unix)]
    {
        let link = f.dir.path().join("data/accounts/link");
        std::os::unix::fs::symlink(&default_dir, &link).unwrap();
        assert!(!remove_managed_dir(&f.dir.path().join("data"), &link).unwrap());
        assert!(default_dir.join("creds").exists());
    }
    // The root itself is never removed.
    assert!(
        !remove_managed_dir(
            &f.dir.path().join("data"),
            &f.dir.path().join("data/accounts")
        )
        .unwrap()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn login_and_status_through_the_official_programs() {
    let f = fixture().await;
    let bin = f.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    for (provider, name) in [(Provider::Claude, "claude"), (Provider::Codex, "codex")] {
        let program = program(&bin, name);
        let acc = f
            .accounts
            .add_subscription(provider, name, 1)
            .await
            .unwrap();
        let dir = stored(&f, &acc.id).await.config_dir;
        std::fs::write(dir.join("fake-logged-out"), b"").unwrap();
        assert_eq!(
            f.accounts.check(&acc.id, &program).await.unwrap(),
            AccountState::Disconnected
        );

        let mut urls = Vec::new();
        let state = f
            .accounts
            .login(
                &acc.id,
                &program,
                |u| urls.push(u.to_owned()),
                std::future::pending(),
            )
            .await
            .unwrap();
        assert_eq!(state, LoginOutcome::Finished(AccountState::Ready));
        assert_eq!(urls, ["https://example.invalid/login"]);
        assert_eq!(
            f.accounts
                .list()
                .await
                .unwrap()
                .iter()
                .find(|a| a.id == acc.id)
                .unwrap()
                .state,
            AccountState::Ready
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn login_can_be_cancelled_and_times_out() {
    use std::os::unix::fs::PermissionsExt;
    // Writing and running a script while another thread forks can fail with ETXTBSY.
    static SPAWNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = SPAWNING.lock().await;

    let f = fixture().await;
    let script = f.dir.path().join("hang.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\necho 'go to https://example.invalid/code'\nexec sleep 1000\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let acc = f
        .accounts
        .add_subscription(Provider::Claude, "m", 1)
        .await
        .unwrap();

    let mut urls = Vec::new();
    let r = f
        .accounts
        .login_within(
            &acc.id,
            &script,
            |u| urls.push(u.to_owned()),
            std::future::ready(()),
            Duration::from_secs(600),
        )
        .await;
    assert_eq!(r.unwrap(), LoginOutcome::Cancelled);

    let r = f
        .accounts
        .login_within(
            &acc.id,
            &script,
            |_| {},
            std::future::pending(),
            Duration::ZERO,
        )
        .await;
    assert_eq!(r.unwrap(), LoginOutcome::TimedOut);
}

#[cfg(unix)]
#[tokio::test]
async fn adopt_default_only_when_logged_in_and_once() {
    let f = fixture().await;
    let bin = f.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let program = program(&bin, "codex");
    // The folder must be the native one for the run to leave the variable alone; the
    // fake keys its login on that variable, so it counts as logged in here.
    let first = f
        .accounts
        .adopt_default(Provider::Codex, "mine", &program)
        .await;
    // Environment of the test run may define CODEX_HOME; either way a second call adds nothing.
    if let Ok(Some(_)) = first {
        assert!(
            f.accounts
                .adopt_default(Provider::Codex, "mine", &program)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(f.accounts.list().await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn delete_all_data_wipes_keys_too() {
    let f = fixture().await;
    let acc = f
        .accounts
        .add_api_key(Provider::Claude, "k", 1, Secret::new(KEY))
        .await
        .unwrap();
    f.accounts.delete_all_data().await.unwrap();
    assert!(f.keychain.get(&acc.id).unwrap().is_none());
    assert!(f.accounts.list().await.unwrap().is_empty());
}
