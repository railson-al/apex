//! The app log: `<data dir>/logs/app/apex.<date>.log`, one file a day, the last seven kept.
//! `tracing-appender` brings the non-blocking writer thread and the retention, which would
//! otherwise be our own code. Nothing here ever receives a key: commands are not logged
//! with their arguments.

use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{Builder, Rotation};
use tracing_subscriber::EnvFilter;

const KEEP_FILES: usize = 7;

/// Keep the guard alive until exit: dropping it flushes and stops the writer thread.
pub fn init(logs_dir: &Path) -> Option<WorkerGuard> {
    // The appender prints an error to stderr when the folder is missing on a first run.
    let _ = std::fs::create_dir_all(logs_dir.join("app"));
    let filter = || EnvFilter::try_from_env("APEX_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let file = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("apex")
        .filename_suffix("log")
        .max_log_files(KEEP_FILES)
        .build(logs_dir.join("app"));
    let guard = match file {
        Ok(appender) => {
            let (writer, guard) = tracing_appender::non_blocking(appender);
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter())
                .with_ansi(false)
                .with_writer(writer)
                .try_init();
            Some(guard)
        }
        Err(e) => {
            // Better a log on stderr than none.
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter())
                .try_init();
            tracing::warn!(error = %e, "cannot write the log file, logging to stderr");
            None
        }
    };
    install_panic_hook();
    guard
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()));
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("(no message)");
        tracing::error!(
            location = place.as_deref().unwrap_or("?"),
            "panic: {message}"
        );
        previous(info);
    }));
}
