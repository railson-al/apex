//! Closing, the tray and quitting.
//!
//! Closing the window with agents running destroys the window and its webview (the memory
//! goal in the tray is a fraction of the one with a window) and leaves the engine alive
//! behind a tray icon. Closing with nothing running quits. Quitting always goes through
//! `Engine::shutdown`, with a time limit.

use std::sync::atomic::Ordering;
use std::time::Duration;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};

use crate::labels::Lang;
use crate::shell::{Shell, notify, own};
use crate::window::{self, MAIN};

const TRAY: &str = "tray";
/// Agents and terminals get this long to stop; then the app exits anyway.
const SHUTDOWN_LIMIT: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Keep the engine, drop the window, show a tray icon.
    Tray,
    Quit,
}

pub fn close_action(running_agents: usize) -> CloseAction {
    if running_agents > 0 {
        CloseAction::Tray
    } else {
        CloseAction::Quit
    }
}

pub fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    let WindowEvent::CloseRequested { api, .. } = event else {
        return;
    };
    if window.label() != MAIN {
        return;
    }
    api.prevent_close();
    let app = window.app_handle();
    if let Some(w) = app.get_webview_window(MAIN) {
        window::save_size(&w, &app.state::<Shell>().window_file());
    }
    match close_action(app.state::<Shell>().engine().running_agents()) {
        CloseAction::Quit => quit(app),
        CloseAction::Tray => {
            if let Err(e) = window.destroy() {
                tracing::error!(error = %e, "cannot destroy the window");
                return;
            }
            enter_tray(app);
        }
    }
}

pub fn on_run_event(app: &AppHandle, event: RunEvent) {
    match event {
        // Without windows Tauri wants to exit. Only `quit` decides that (it exits with a code).
        RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        RunEvent::Exit => app.state::<Shell>().abort_tasks(),
        _ => {}
    }
}

/// Brings the window back (creating it if the app was in the tray) and focuses it.
pub fn show_window(app: &AppHandle) {
    let handle = app.clone();
    // Windows are created on the main thread: this is also called from other threads.
    if let Err(e) = app.run_on_main_thread(move || {
        if handle.state::<Shell>().quitting.load(Ordering::SeqCst) {
            return;
        }
        hide_tray(&handle);
        match window::open(&handle) {
            Ok(w) => {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
            Err(e) => tracing::error!(error = %e, "cannot open the window"),
        }
    }) {
        tracing::error!(error = %e, "cannot reach the main thread");
    }
}

/// Hidden, not removed: on Linux a removed icon stays registered on D-Bus, so the next one
/// would fail to register under the same name and never show up.
fn hide_tray(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY)
        && let Err(e) = tray.set_visible(false)
    {
        tracing::warn!(error = %e, "cannot hide the tray icon");
    }
}

fn enter_tray(app: &AppHandle) {
    let shell = app.state::<Shell>();
    let settings = shell.settings();
    let labels = Lang::resolve(settings.language).labels();
    let shown = (|| {
        let open_item = MenuItem::with_id(app, "open", labels.open, true, None::<&str>)?;
        let quit_item = MenuItem::with_id(app, "quit", labels.quit, true, None::<&str>)?;
        let menu = Menu::with_items(app, &[&open_item, &quit_item])?;
        if let Some(tray) = app.tray_by_id(TRAY) {
            // The language may have changed since the last time.
            tray.set_menu(Some(menu))?;
            return tray.set_visible(true);
        }
        let mut tray = TrayIconBuilder::with_id(TRAY)
            .menu(&menu)
            .show_menu_on_left_click(false)
            .tooltip("Apex")
            .on_menu_event(|app, event| match event.id().as_ref() {
                "open" => show_window(app),
                "quit" => quit(app),
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    show_window(tray.app_handle());
                }
            });
        if let Some(icon) = app.default_window_icon() {
            tray = tray.icon(icon.clone());
        }
        tray.build(app).map(drop)
    })();
    if let Err(e) = shown {
        // Not fatal: a second launch still brings the window back (single instance).
        tracing::error!(error = %e, "cannot show the tray icon");
    }
    // Some desktops (GNOME without the extension) show no tray icon at all, so say it.
    if settings.notify {
        notify(app, labels.tray_title, labels.tray_body);
    }
}

/// Stops everything, then exits. Safe to call more than once.
pub fn quit(app: &AppHandle) {
    let shell = app.state::<Shell>();
    if shell.quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(w) = app.get_webview_window(MAIN) {
        window::save_size(&w, &shell.window_file());
        let _ = w.hide();
    }
    hide_tray(app);
    let engine = shell.engine().clone();
    let handle = app.clone();
    own(app, async move {
        if tokio::time::timeout(SHUTDOWN_LIMIT, engine.shutdown())
            .await
            .is_err()
        {
            tracing::warn!("the engine did not stop in time, exiting anyway");
        }
        handle.exit(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_with_agents_running_goes_to_the_tray() {
        assert_eq!(close_action(1), CloseAction::Tray);
        assert_eq!(close_action(8), CloseAction::Tray);
    }

    #[test]
    fn closing_with_nothing_running_quits() {
        assert_eq!(close_action(0), CloseAction::Quit);
    }
}
