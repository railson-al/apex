//! The main window: created here (not from tauri.conf.json) because it is destroyed when
//! the app goes to the tray and created again on reopen.

use std::path::Path;
use std::time::Duration;

use apex_core::model::Theme;
use serde::{Deserialize, Serialize};
use tauri::webview::{NewWindowResponse, Url};
use tauri::window::Color;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::shell::{Shell, own};

pub const MAIN: &str = "main";
const DEFAULT_SIZE: (f64, f64) = (1440.0, 960.0);
const MIN_SIZE: (f64, f64) = (1080.0, 640.0);
const MAX_SIZE: f64 = 16_384.0;
/// The UI shows the window after its first frame. If it never does (a script error before
/// React renders), the window must not stay invisible.
const SHOW_FALLBACK: Duration = Duration::from_secs(4);

// The app's own background (`--side` in styles.css), so a frame the page has not painted
// yet is not white.
const LIGHT: Color = Color(0xF1, 0xF3, 0xF3, 0xFF);
const DARK: Color = Color(0x15, 0x17, 0x18, 0xFF);

/// Logical size, kept in `<data dir>/window.json`. The position is not kept: Wayland ignores
/// it, and a saved one can land off-screen after a monitor change.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedSize {
    pub width: f64,
    pub height: f64,
}

impl SavedSize {
    /// Anything unusable falls back to the default; usable values are clamped.
    pub fn clamped(self) -> Self {
        let ok = |v: f64| v.is_finite() && v > 0.0;
        if !ok(self.width) || !ok(self.height) {
            return Self {
                width: DEFAULT_SIZE.0,
                height: DEFAULT_SIZE.1,
            };
        }
        Self {
            width: self.width.clamp(MIN_SIZE.0, MAX_SIZE),
            height: self.height.clamp(MIN_SIZE.1, MAX_SIZE),
        }
    }
}

pub fn load_size(file: &Path) -> SavedSize {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<SavedSize>(&bytes).ok())
        .unwrap_or(SavedSize {
            width: DEFAULT_SIZE.0,
            height: DEFAULT_SIZE.1,
        })
        .clamped()
}

/// Remembers the size unless the window is maximized or fullscreen (then the restored size
/// is the one worth keeping, which is already in the file).
pub fn save_size(window: &WebviewWindow, file: &Path) {
    if window.is_maximized().unwrap_or(false) || window.is_fullscreen().unwrap_or(false) {
        return;
    }
    let (Ok(size), Ok(scale)) = (window.inner_size(), window.scale_factor()) else {
        return;
    };
    let logical = size.to_logical::<f64>(scale);
    let saved = SavedSize {
        width: logical.width,
        height: logical.height,
    }
    .clamped();
    // A few bytes, written once when the window closes.
    if let Ok(json) = serde_json::to_vec(&saved)
        && let Err(e) = std::fs::write(file, json)
    {
        tracing::warn!(error = %e, "cannot save the window size");
    }
}

/// Only the app's own pages may load in the window. Anything else opens in the browser
/// through the opener (a link the UI chose) or not at all.
pub fn navigation_allowed(url: &Url) -> bool {
    match url.scheme() {
        "tauri" => true,
        // Windows serves the app from http(s)://tauri.localhost.
        "http" | "https" => {
            url.host_str() == Some("tauri.localhost")
                || (cfg!(debug_assertions)
                    && url.host_str() == Some("127.0.0.1")
                    && url.port() == Some(1420))
        }
        _ => false,
    }
}

/// Creates the window hidden, or returns the one that exists.
pub fn open(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    if let Some(window) = app.get_webview_window(MAIN) {
        return Ok(window);
    }
    let shell = app.state::<Shell>();
    let settings = shell.settings();
    let size = load_size(&shell.window_file());
    let window = WebviewWindowBuilder::new(app, MAIN, WebviewUrl::App("index.html".into()))
        .title("Apex")
        .inner_size(size.width, size.height)
        .min_inner_size(MIN_SIZE.0, MIN_SIZE.1)
        .decorations(false)
        .resizable(true)
        .visible(false)
        .devtools(cfg!(debug_assertions))
        .on_navigation(navigation_allowed)
        .on_new_window(|_url, _features| NewWindowResponse::Deny)
        .build()?;
    let dark = match settings.theme {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::System => window.theme().is_ok_and(|t| t == tauri::Theme::Dark),
    };
    window.set_background_color(Some(if dark { DARK } else { LIGHT }))?;

    let handle = app.clone();
    own(app, async move {
        tokio::time::sleep(SHOW_FALLBACK).await;
        if let Some(window) = handle.get_webview_window(MAIN)
            && !window.is_visible().unwrap_or(true)
        {
            tracing::warn!("the UI did not show the window in time, showing it");
            let _ = window.show();
        }
    });
    Ok(window)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap_or_else(|e| panic!("bad test url {s}: {e}"))
    }

    #[test]
    fn only_the_apps_own_pages_may_load() {
        assert!(navigation_allowed(&url("tauri://localhost/index.html")));
        assert!(navigation_allowed(&url("http://tauri.localhost/")));
        assert!(navigation_allowed(&url("https://tauri.localhost/")));
        assert!(!navigation_allowed(&url("https://example.com/")));
        assert!(!navigation_allowed(&url("http://localhost:1420/")));
        assert!(!navigation_allowed(&url("file:///etc/passwd")));
        assert!(!navigation_allowed(&url("javascript:alert(1)")));
        assert!(!navigation_allowed(&url(
            "https://tauri.localhost.evil.com/"
        )));
    }

    #[test]
    fn saved_sizes_are_clamped_and_bad_ones_replaced() {
        let small = SavedSize {
            width: 200.0,
            height: 100.0,
        }
        .clamped();
        assert_eq!((small.width, small.height), MIN_SIZE);
        let huge = SavedSize {
            width: 1e9,
            height: 5000.0,
        }
        .clamped();
        assert_eq!((huge.width, huge.height), (MAX_SIZE, 5000.0));
        for bad in [f64::NAN, f64::INFINITY, -5.0, 0.0] {
            let fixed = SavedSize {
                width: bad,
                height: 800.0,
            }
            .clamped();
            assert_eq!((fixed.width, fixed.height), DEFAULT_SIZE);
        }
    }

    #[test]
    fn the_size_file_round_trips_and_survives_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("window.json");
        assert_eq!(
            load_size(&file),
            SavedSize {
                width: 1440.0,
                height: 960.0
            }
        );
        std::fs::write(&file, br#"{"width":1300.0,"height":700.0}"#).unwrap();
        assert_eq!(
            load_size(&file),
            SavedSize {
                width: 1300.0,
                height: 700.0
            }
        );
        std::fs::write(&file, b"not json").unwrap();
        assert_eq!(
            load_size(&file),
            SavedSize {
                width: 1440.0,
                height: 960.0
            }
        );
    }
}
