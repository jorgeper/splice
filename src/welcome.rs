//! The first-run walkthrough: how Splice works, the Screen Recording
//! permission on macOS, the shortcuts, saving, and a first capture.
//!
//! It opens until it is finished, skipped or closed once, and Settings opens
//! it again. Its controls are the Settings window's own, so every change it
//! makes goes through the same commands.

use super::{error, settings};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const LABEL: &str = "welcome";

pub fn open(app: &AppHandle) -> Result<(), String> {
    let window = match app.get_webview_window(LABEL) {
        Some(window) => window,
        None => {
            let window =
                WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("welcome.html".into()))
                    .title("Welcome to Splice")
                    .inner_size(620., 640.)
                    .min_inner_size(460., 520.)
                    .center()
                    .build()
                    .map_err(error)?;
            // Closing the window counts as skipping the walkthrough.
            let app = app.clone();
            window.on_window_event(move |event| {
                if let WindowEvent::CloseRequested { .. } = event {
                    let _ = settings::finish_welcome(&app);
                }
            });
            window
        }
    };
    let _ = window.unminimize();
    window.show().map_err(error)?;
    window.set_focus().map_err(error)
}

#[tauri::command]
pub async fn welcome_open(app: AppHandle) -> Result<(), String> {
    open(&app)
}

#[tauri::command]
pub async fn welcome_done(app: AppHandle) -> Result<(), String> {
    settings::finish_welcome(&app)?;
    if let Some(window) = app.get_webview_window(LABEL) {
        window.destroy().map_err(error)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn welcome_capture(app: AppHandle) {
    super::start(&app);
}

/// Shows the system's Screen Recording prompt. macOS shows it only once;
/// after that the permission is changed in System Settings.
#[tauri::command]
pub async fn welcome_request_recording() {
    #[cfg(target_os = "macos")]
    core_graphics::access::ScreenCaptureAccess.request();
}

#[tauri::command]
pub async fn welcome_open_privacy() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
        .spawn()
        .map_err(error)?;
    Ok(())
}

/// macOS applies a new Screen Recording permission only after Splice restarts.
#[tauri::command]
pub async fn welcome_restart(app: AppHandle) {
    app.restart();
}
