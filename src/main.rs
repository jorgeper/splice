#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod agent;
mod editor;
mod open;
mod platform;
mod project;
mod recording;
mod settings;
mod uninstall;
mod welcome;

use image::RgbaImage;
use std::{
    io::Cursor,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tauri::{
    AppHandle, Manager, State, WebviewWindow, Wry,
    ipc::Response,
    menu::{MenuBuilder, MenuItem},
    tray::TrayIconBuilder,
};
use tauri_plugin_dialog::DialogExt;

#[derive(Clone, Copy)]
struct Bounds {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}
struct Shot {
    image: RgbaImage,
    bounds: Bounds,
    monitor_id: u32,
    focus: Option<platform::Focus>,
}
type Session = Mutex<Option<Shot>>;
/// The PNG of the most recent capture, or of its edited version once copied or saved.
#[derive(Default)]
struct Last(Mutex<Option<Vec<u8>>>);
/// Captures taken since Splice started, which the walkthrough watches for.
static CAPTURES: AtomicU64 = AtomicU64::new(0);
fn captures() -> u64 {
    CAPTURES.load(Ordering::Relaxed)
}
/// Tray menu items whose text or state changes while Splice runs.
struct Menu {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    capture: MenuItem<Wry>,
    copy_last: MenuItem<Wry>,
    /// Record region…, or Stop recording while one runs.
    record: MenuItem<Wry>,
}
fn set_record_item(app: &AppHandle, recording: bool) {
    if let Some(menu) = app.try_state::<Menu>() {
        let _ = menu.record.set_text(if recording {
            "Stop recording"
        } else {
            "Record region…"
        });
    }
}

fn take_frame() -> Result<Shot, String> {
    let focus = platform::foreground();
    let (x, y) = platform::pointer()?;
    let monitor = xcap::Monitor::from_point(x, y).map_err(error)?;
    let bounds = Bounds {
        x: monitor.x().map_err(error)?,
        y: monitor.y().map_err(error)?,
        width: monitor.width().map_err(error)?,
        height: monitor.height().map_err(error)?,
    };
    let options = xcap::VideoRecorderOptions::default()
        .fps(10)
        .captures_cursor(false)
        .excludes_own_windows(false);
    let (recorder, frames) = monitor
        .video_recorder_with_options(options)
        .map_err(error)?;
    recorder.start().map_err(error)?;
    let frame = frames.recv_timeout(Duration::from_secs(5));
    drop(frames);
    recorder.stop().map_err(error)?;
    let frame = frame.map_err(|_| {
        "No screen image arrived. Check screen capture permissions and try again.".to_string()
    })?;
    let image =
        RgbaImage::from_raw(frame.width, frame.height, frame.raw).ok_or("Invalid screen image")?;
    Ok(Shot {
        image,
        bounds,
        monitor_id: monitor.id().map_err(error)?,
        focus,
    })
}
fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn png(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(error)?;
    Ok(bytes.into_inner())
}
fn remember(app: &AppHandle, png: Vec<u8>) {
    if let Ok(mut last) = app.state::<Last>().0.lock() {
        *last = Some(png);
    }
    if let Some(menu) = app.try_state::<Menu>() {
        let _ = menu.copy_last.set_enabled(true);
    }
}
fn copy_last(app: &AppHandle) -> Result<(), String> {
    let png = app
        .state::<Last>()
        .0
        .lock()
        .map_err(error)?
        .clone()
        .ok_or("There is no screenshot to copy yet.")?;
    let image = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .map_err(error)?
        .into_rgba8();
    copy_image(image)
}
/// Hands a finished capture to the editor or the clipboard, as Settings say.
fn deliver(
    app: &AppHandle,
    image: RgbaImage,
    focus: Option<platform::Focus>,
) -> Result<(), String> {
    let bytes = png(&image)?;
    CAPTURES.fetch_add(1, Ordering::Relaxed);
    remember(app, bytes.clone());
    match settings::current(app).after_capture {
        settings::AfterCapture::Edit => editor::open(app, bytes, focus),
        settings::AfterCapture::Copy => {
            settings::keep(app, &bytes, None);
            copy_image(image)?;
            if let Some(target) = focus {
                platform::restore(target);
            }
            Ok(())
        }
    }
}
fn copy_image(image: RgbaImage) -> Result<(), String> {
    arboard::Clipboard::new()
        .map_err(error)?
        .set_image(arboard::ImageData {
            width: image.width() as usize,
            height: image.height() as usize,
            bytes: image.into_raw().into(),
        })
        .map_err(error)
}

#[tauri::command]
async fn freeze(session: State<'_, Session>) -> Result<Response, String> {
    let (shot, bytes) = tauri::async_runtime::spawn_blocking(|| {
        let shot = take_frame()?;
        let bytes = png(&shot.image)?;
        Ok::<_, String>((shot, bytes))
    })
    .await
    .map_err(error)??;
    *session.lock().map_err(error)? = Some(shot);
    Ok(Response::new(bytes))
}
#[tauri::command]
async fn reveal(window: WebviewWindow, session: State<'_, Session>) -> Result<(), String> {
    let bounds = session
        .lock()
        .map_err(error)?
        .as_ref()
        .ok_or("Capture expired")?
        .bounds;
    let (sender, receiver) = std::sync::mpsc::channel();
    let overlay = window.clone();
    window
        .run_on_main_thread(move || {
            let result = platform::place(&overlay, bounds)
                .and_then(|_| overlay.show().map_err(error))
                .and_then(|_| overlay.set_focus().map_err(error));
            let _ = sender.send(result);
        })
        .map_err(error)?;
    tauri::async_runtime::spawn_blocking(move || receiver.recv().map_err(error)?)
        .await
        .map_err(error)?
}

#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
struct Region {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}
fn crop(image: &RgbaImage, r: Region) -> Result<RgbaImage, String> {
    if r.width == 0
        || r.height == 0
        || r.x.checked_add(r.width).is_none_or(|v| v > image.width())
        || r.y.checked_add(r.height).is_none_or(|v| v > image.height())
    {
        return Err("Selection outside the captured image".into());
    }
    Ok(image::imageops::crop_imm(image, r.x, r.y, r.width, r.height).to_image())
}
#[tauri::command]
async fn finish(
    window: WebviewWindow,
    session: State<'_, Session>,
    region: Option<Region>,
) -> Result<(), String> {
    let shot = session.lock().map_err(error)?.take();
    window.hide().map_err(error)?;
    if let Some(shot) = shot {
        if let Some(r) = region {
            deliver(window.app_handle(), crop(&shot.image, r)?, shot.focus)?;
        } else if let Some(target) = shot.focus {
            platform::restore(target);
        }
    }
    Ok(())
}
fn alert(app: &AppHandle, message: impl Into<String>) {
    app.dialog().message(message).title("Splice").show(|_| {});
}
#[tauri::command]
fn report(window: WebviewWindow, message: String) {
    alert(window.app_handle(), message);
}
fn capture_failed(app: &AppHandle, message: String) {
    #[cfg(target_os = "macos")]
    if !core_graphics::access::ScreenCaptureAccess.preflight() || message.contains("declined TCC") {
        // ScreenCaptureKit may have just opened its own consent sheet.
        // Keep recovery guidance in the menu so the system sheet stays usable.
        if let Some(menu) = app.try_state::<Menu>() {
            let _ = menu
                .capture
                .set_text("Retry capture after allowing Screen Recording");
        }
        return;
    }
    alert(app, message);
}
#[tauri::command]
fn report_capture(window: WebviewWindow, message: String) {
    capture_failed(window.app_handle(), message);
}
fn reset_capture_item(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    if let Some(menu) = app.try_state::<Menu>() {
        let _ = menu.capture.set_text("Capture region");
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}
/// Starts a window for one of Splice's own pages. What the web view offers a
/// browser is off: its keys (F5 and Ctrl+R reload, Ctrl+P prints) and its
/// right-click menu (Refresh, Back). Reloading a page throws away what it
/// holds, in the screenshot editor the capture and every mark on it.
fn window<'a>(
    app: &'a AppHandle,
    label: &str,
    page: &str,
) -> tauri::WebviewWindowBuilder<'a, Wry, AppHandle> {
    tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::App(page.into()))
        .browser_accelerator_keys(false)
        .initialization_script(NO_BROWSER_MENU)
        // A window taller than the screen has room for, as Settings on a
        // 1080p laptop at 150 %, is centred with its title bar above the
        // screen and its buttons under the taskbar. It is made to fit.
        .prevent_overflow()
}
/// Text fields keep their menu, for cut, copy and paste.
const NO_BROWSER_MENU: &str = "addEventListener('contextmenu', event => { \
    if (!event.target.closest?.('input, textarea')) event.preventDefault(); });";
/// The overlay a region is chosen on, made with Splice and kept until it quits.
const CAPTURE: &str = "capture";
const CANCEL_CAPTURE: &str = "window.cancelCapture?.()";
fn start(app: &AppHandle) {
    if recording::capturing(app) {
        return;
    }
    reset_capture_item(app);
    if let Some(window) = app.get_webview_window("capture") {
        let _ = window.eval("window.startCapture?.()");
    }
}
/// Starts choosing an area to record, or stops the recording that runs.
fn toggle_recording(app: &AppHandle) {
    if recording::active(app) {
        recording::stop(app);
        return;
    }
    if recording::capturing(app) {
        return;
    }
    reset_capture_item(app);
    if let Some(window) = app.get_webview_window("capture")
        && let Err(e) = window.eval("window.startCapture?.('recording')")
    {
        alert(app, error(e));
    }
}
/// Captures the whole display under the pointer, with no region to drag.
fn capture_screen(app: &AppHandle) {
    if recording::capturing(app) {
        return;
    }
    reset_capture_item(app);
    // A region selection on screen would end up in the image.
    let selecting = app
        .get_webview_window("capture")
        .is_some_and(|window| window.is_visible().unwrap_or(false));
    if selecting {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = take_frame().and_then(|shot| deliver(&app, shot.image, shot.focus));
        if let Err(message) = result {
            capture_failed(&app, message);
        }
    });
}
fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "capture" => start(app),
        "screen" => capture_screen(app),
        "record" => toggle_recording(app),
        "movie" => {
            if !recording::capturing(app)
                && let Some(window) = app.get_webview_window("capture")
                && let Err(e) = window.eval("window.startCapture?.('movie')")
            {
                alert(app, error(e));
            }
        }
        "open-image" => open::pick(app),
        "open-project" => project::pick(app),
        "copy-last" => {
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(e) = copy_last(&app) {
                    alert(&app, e);
                }
            });
        }
        "folder" => {
            if let Err(e) = settings::show_folder(app) {
                alert(app, e);
            }
        }
        "settings" => {
            if let Err(e) = settings::open(app) {
                alert(app, e);
            }
        }
        "uninstall" => uninstall::start(app),
        "quit" if recording::capturing(app) => {
            alert(
                app,
                "Please stop recording and wait for it to finish before quitting.",
            );
        }
        "quit" => app.exit(0),
        _ => {}
    }
}
fn main() {
    let builder = tauri::Builder::default();
    // First of the plugins: a second Splice hands its files to the one that
    // runs, and ends before it makes a tray icon or claims a shortcut. macOS
    // starts an app only once by itself.
    #[cfg(windows)]
    let builder = builder.plugin(
        tauri_plugin_single_instance::Builder::new()
            .callback(|app, args, folder| {
                let args = args.into_iter().map(Into::into);
                open::open(app, open::files(args, folder.as_ref()));
            })
            .build(),
    );
    builder
        .manage(agent::Shares::default())
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::Destroyed => {
                agent::disconnect(window);
                settings::window_closed(window.app_handle(), window.label());
            }
            tauri::WindowEvent::CloseRequested { api, .. } if window.label() == CAPTURE => {
                // Every capture and recording starts in this window, which is
                // made once. Alt+F4 while choosing an area destroyed it: Splice
                // quit when no other window was open, and otherwise could not
                // capture again until it was restarted. Closing it now gives
                // the selection up, as Escape does.
                api.prevent_close();
                if let Some(overlay) = window.app_handle().get_webview_window(CAPTURE) {
                    let _ = overlay.eval(CANCEL_CAPTURE);
                }
            }
            _ => {}
        })
        .manage(Session::default())
        .manage(editor::Editors::default())
        .manage(Last::default())
        .manage(recording::Store::default())
        .manage(project::Projects::default())
        .register_uri_scheme_protocol("track", project::stream)
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .invoke_handler(tauri::generate_handler![
            agent::agent_share,
            agent::agent_unshare,
            agent::agent_reply,
            freeze,
            reveal,
            finish,
            report,
            report_capture,
            recording::recording_start,
            recording::recording_status,
            recording::recorder_frame,
            recording::move_recorder,
            recording::arrange_windows,
            recording::arrange_action,
            recording::recording_stop,
            recording::movie::movie_inputs,
            recording::movie::preview::find_playback,
            recording::movie::preview::movie_test,
            recording::movie::preview::movie_test_stop,
            project::project_info,
            project::media::project_media,
            project::project_overview,
            project::project_save,
            project::project_asset,
            project::project_export,
            project::youtube::youtube_choose,
            project::youtube::youtube_upload,
            project::project_reveal,
            recording::video_info,
            recording::video_bytes,
            recording::video_save,
            recording::video_copy,
            recording::video_reveal,
            editor::editor_image,
            editor::export_image,
            settings::settings_read,
            settings::settings_write,
            settings::settings_recording,
            settings::settings_choose_folder,
            settings::settings_show_folder,
            settings::settings_launch_at_login,
            welcome::welcome_open,
            welcome::welcome_done,
            welcome::welcome_capture,
            welcome::welcome_request_recording,
            welcome::welcome_open_privacy,
            welcome::welcome_restart
        ])
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let capture = MenuItem::with_id(app, "capture", "Capture region", true, None::<&str>)?;
            let copy_last =
                MenuItem::with_id(app, "copy-last", "Copy last image", false, None::<&str>)?;
            let record = MenuItem::with_id(app, "record", "Record region…", true, None::<&str>)?;
            let menu = MenuBuilder::new(app)
                .item(&capture)
                .text("screen", "Capture entire screen")
                .item(&record)
                .text("movie", "Record video project…");
            #[cfg(windows)]
            let menu = menu.text("open-image", "Open image…");
            let menu = menu
                .text("open-project", "Open video project…")
                .separator()
                .item(&copy_last)
                .text("folder", "Open screenshot folder")
                .separator()
                .text("settings", "Settings…")
                .text("uninstall", "Uninstall Splice…")
                .separator()
                .text("quit", "Quit Splice")
                .build()?;
            app.manage(Menu {
                capture,
                copy_last,
                record,
            });
            TrayIconBuilder::new()
                .icon(tauri::include_image!("icons/tray.png"))
                .tooltip("Splice")
                .menu(&menu)
                .on_menu_event(|app, event| on_menu(app, event.id().as_ref()))
                .build(app)?;
            if let Err(e) = settings::init(app.handle()) {
                let app = app.handle().clone();
                let message = format!(
                    "{e} Capture from the Splice menu, or pick another shortcut in Settings."
                );
                // In turn with what a file that Splice was started for says.
                tauri::async_runtime::spawn_blocking(move || open::say(&app, message));
            }
            if !settings::current(app.handle()).welcomed
                && let Err(e) = welcome::open(app.handle())
            {
                alert(app.handle(), e);
            }
            #[cfg(windows)]
            open::open(
                app.handle(),
                open::files(
                    std::env::args_os(),
                    &std::env::current_dir().unwrap_or_default(),
                ),
            );
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("Splice could not start")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                recording::shutdown(app);
                agent::shutdown(app);
                project::shutdown(app);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_overlay_has_what_closing_it_calls() {
        let page = include_str!("../ui/capture.js");
        let name = CANCEL_CAPTURE.trim_end_matches("?.()");
        assert!(page.contains(&format!("{name} = ")));
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["app"]["windows"][0]["label"], CAPTURE);
    }
    #[test]
    fn crop_preserves_dimensions_and_every_edge_pixel() {
        let source = RgbaImage::from_fn(240, 160, |x, y| image::Rgba([x as u8, y as u8, 128, 255]));
        let out = crop(
            &source,
            Region {
                x: 15,
                y: 12,
                width: 200,
                height: 100,
            },
        )
        .unwrap();
        assert_eq!(out.dimensions(), (200, 100));
        for (x, y, pixel) in out.enumerate_pixels() {
            assert_eq!(pixel, source.get_pixel(x + 15, y + 12));
        }
    }
}
