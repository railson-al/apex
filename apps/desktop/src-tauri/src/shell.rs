//! App state, startup and the one task that carries engine events to the window.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use apex_core::accounts::SystemKeychain;
use apex_core::engine::{Engine, EngineConfig};
use apex_core::model::{Event, Settings};
use apex_core::platform;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::broadcast::error::RecvError;

use crate::alerts::{self, Tracker};
use crate::labels::Lang;
use crate::window::MAIN;
use crate::{commands, lifecycle, logging};

pub struct Shell {
    engine: Engine,
    data_dir: PathBuf,
    settings: Mutex<Settings>,
    pub quitting: AtomicBool,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

/// A poisoned lock only means another thread panicked; the data is still whole here.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shell {
    pub fn engine(&self) -> &Engine {
        &self.engine
    }
    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }
    pub fn window_file(&self) -> PathBuf {
        self.data_dir.join("window.json")
    }
    pub fn abort_tasks(&self) {
        for task in lock(&self.tasks).drain(..) {
            task.abort();
        }
    }
}

/// Runs a task that the app owns: it is aborted when the app exits.
pub fn own(app: &AppHandle, task: impl Future<Output = ()> + Send + 'static) {
    let handle = tauri::async_runtime::spawn(task);
    let shell = app.state::<Shell>();
    let mut tasks = lock(&shell.tasks);
    tasks.retain(|t| !t.inner().is_finished());
    tasks.push(handle);
}

/// A system notification. The D-Bus call blocks, so it runs on the blocking pool.
pub fn notify(app: &AppHandle, title: &str, body: &str) {
    let (app, title, body) = (app.clone(), title.to_owned(), body.to_owned());
    own(&app.clone(), async move {
        let result = tauri::async_runtime::spawn_blocking(move || {
            app.notification().builder().title(title).body(body).show()
        })
        .await;
        match result {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!(error = %e, "cannot show the notification"),
            Err(e) => tracing::warn!(error = %e, "the notification task failed"),
        }
    });
}

pub fn run() {
    let data_dir = match platform::data_dir() {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("apex: {e}");
            std::process::exit(1);
        }
    };
    let _log_guard = logging::init(&data_dir.join("logs"));
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "starting");

    let built = tauri::Builder::default()
        // First, so a second launch never gets as far as opening the engine.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            lifecycle::show_window(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .on_window_event(lifecycle::on_window_event)
        .setup(move |app| {
            let shell = start(app.handle(), data_dir)?;
            app.manage(shell.engine.clone());
            app.manage(shell);
            let handle = app.handle().clone();
            own(&handle.clone(), forward_events(handle.clone()));
            own(&handle.clone(), quit_on_signal(handle.clone()));
            lifecycle::show_window(&handle);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::snapshot,
            commands::thread_items,
            commands::add_project,
            commands::trust_project,
            commands::remove_project,
            commands::set_allowed_accounts,
            commands::connect_account,
            commands::set_account_key,
            commands::login_account,
            commands::cancel_login,
            commands::set_account_slots,
            commands::update_account,
            commands::disconnect_account,
            commands::list_branches,
            commands::create_thread,
            commands::send_message,
            commands::stop_thread,
            commands::delete_thread,
            commands::set_thread_selection,
            commands::set_thread_permission,
            commands::answer_permission,
            commands::create_task,
            commands::move_task,
            commands::approve_plan,
            commands::approve_review,
            commands::request_plan_change,
            commands::return_task,
            commands::merge_pr,
            commands::resume_thread,
            commands::open_thread,
            commands::git_status,
            commands::file_diff,
            commands::commit,
            commands::list_dir,
            commands::pr_refresh,
            commands::pr_file_diff,
            commands::terminal_open,
            commands::terminal_write,
            commands::terminal_resize,
            commands::terminal_close,
            commands::update_settings,
            commands::update_board,
            commands::data_usage,
            commands::clean_worktrees,
            commands::export_data,
            commands::delete_all_data,
            commands::account_usage,
            commands::refresh_models,
            commands::update_program,
            commands::open_logs_dir,
        ])
        .build(tauri::generate_context!());
    match built {
        Ok(app) => app.run(lifecycle::on_run_event),
        Err(e) => {
            tracing::error!(error = %e, "cannot start the app");
            eprintln!("apex: {e}");
            std::process::exit(1);
        }
    }
}

/// Opens the engine. It runs on the main thread before any window exists, so a block here
/// delays the first window and nothing else.
fn start(_app: &AppHandle, data_dir: PathBuf) -> Result<Shell, Box<dyn std::error::Error>> {
    let config = EngineConfig {
        data_dir: data_dir.clone(),
        keychain: Arc::new(SystemKeychain::default()),
    };
    let engine = tauri::async_runtime::block_on(Engine::open(config))?;
    // The language and the notify switch are needed while no window can say them.
    let settings = match tauri::async_runtime::block_on(engine.snapshot()) {
        Ok(snapshot) => snapshot.settings,
        Err(e) => {
            tracing::warn!(error = %e, "no snapshot at startup, using default settings");
            Settings::default()
        }
    };
    Ok(Shell {
        engine,
        data_dir,
        settings: Mutex::new(settings),
        quitting: AtomicBool::new(false),
        tasks: Mutex::new(Vec::new()),
    })
}

/// Reads the snapshot again for what the shell keeps: settings and the notification baseline.
async fn resync(app: &AppHandle, engine: &Engine, tracker: &mut Tracker) {
    match engine.snapshot().await {
        Ok(snapshot) => {
            tracker.reset(&snapshot.threads);
            *lock(&app.state::<Shell>().settings) = snapshot.settings;
        }
        Err(e) => tracing::warn!(error = %e, "cannot refresh the shell state"),
    }
}

/// The only subscriber of the engine: sends events to the window while there is one and
/// turns thread transitions into notifications whether there is a window or not.
async fn forward_events(app: AppHandle) {
    let engine = app.state::<Shell>().engine().clone();
    // Subscribe first, so nothing between the baseline and the loop is lost.
    let mut events = engine.subscribe();
    let mut tracker = Tracker::default();
    resync(&app, &engine, &mut tracker).await;
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(RecvError::Lagged(missed)) => {
                tracing::warn!(missed, "the UI fell behind, asking it to reload");
                resync(&app, &engine, &mut tracker).await;
                Event::Reload
            }
            Err(RecvError::Closed) => break,
        };
        match &event {
            Event::Thread { thread } => {
                if let Some(alert) = tracker.update(thread) {
                    alert_user(&app, &thread.title, alert);
                }
            }
            Event::ThreadRemoved { thread_id } => tracker.remove(thread_id),
            Event::Reload => resync(&app, &engine, &mut tracker).await,
            _ => {}
        }
        if app.get_webview_window(MAIN).is_some()
            && let Err(e) = app.emit_to(MAIN, "core-event", &event)
        {
            tracing::debug!(error = %e, "cannot send an event to the window");
        }
    }
}

fn alert_user(app: &AppHandle, title: &str, alert: alerts::Alert) {
    let settings = app.state::<Shell>().settings();
    let focused = app
        .get_webview_window(MAIN)
        .is_some_and(|w| w.is_focused().unwrap_or(false));
    if !settings.notify || focused {
        return;
    }
    let labels = Lang::resolve(settings.language).labels();
    notify(app, title, &alerts::text(alert, labels));
}

/// SIGINT and SIGTERM quit the same way the tray's Quit does. Where the OS has no SIGTERM
/// only Ctrl+C counts.
async fn quit_on_signal(app: AppHandle) {
    platform::termination_signal().await;
    tracing::info!("termination signal received");
    lifecycle::quit(&app);
}
