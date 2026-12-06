#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod editor;
mod platform;
mod settings;

use image::RgbaImage;
use std::{io::Cursor, sync::Mutex, time::Duration};
use tauri::{
    Manager, State, WebviewWindow, ipc::Response, menu::MenuBuilder, tray::TrayIconBuilder,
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
    focus: Option<platform::Focus>,
}
type Session = Mutex<Option<Shot>>;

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

#[derive(serde::Deserialize)]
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
            let image = crop(&shot.image, r)?;
            let app = window.app_handle();
            match settings::current(app).after_capture {
                settings::AfterCapture::Edit => editor::open(app, image, shot.focus)?,
                settings::AfterCapture::Copy => {
                    settings::keep(app, &png(&image)?, None);
                    copy_image(image)?;
                    if let Some(target) = shot.focus {
                        platform::restore(target);
                    }
                }
            }
        } else if let Some(target) = shot.focus {
            platform::restore(target);
        }
    }
    Ok(())
}
#[tauri::command]
fn report(window: WebviewWindow, message: String) {
    window
        .dialog()
        .message(message)
        .title("Splice")
        .show(|_| {});
}
#[tauri::command]
fn report_capture(window: WebviewWindow, message: String) {
    #[cfg(target_os = "macos")]
    if !core_graphics::access::ScreenCaptureAccess.preflight() || message.contains("declined TCC") {
        // ScreenCaptureKit may have just opened its own consent sheet.
        // Keep recovery guidance in the menu so the system sheet stays usable.
        let item = window.state::<tauri::menu::MenuItem<tauri::Wry>>();
        let _ = item.set_text("Retry capture after allowing Screen Recording");
        return;
    }
    report(window, message);
}
fn start(app: &tauri::AppHandle) {
    #[cfg(target_os = "macos")]
    if let Some(item) = app.try_state::<tauri::menu::MenuItem<tauri::Wry>>() {
        let _ = item.set_text("Capture region");
    }
    if let Some(window) = app.get_webview_window("capture") {
        let _ = window.eval("window.startCapture?.()");
    }
}
fn main() {
    tauri::Builder::default()
        .manage(Session::default())
        .manage(editor::Editors::default())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .invoke_handler(tauri::generate_handler![
            freeze,
            reveal,
            finish,
            report,
            report_capture,
            editor::editor_image,
            editor::export_image,
            settings::settings_read,
            settings::settings_write,
            settings::settings_recording,
            settings::settings_choose_folder,
            settings::settings_show_folder,
            settings::settings_launch_at_login
        ])
        .setup(|app| {
            #[cfg(target_os="macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let capture = tauri::menu::MenuItem::with_id(app, "capture", "Capture region", true, None::<&str>)?;
            #[cfg(target_os="macos")]
            app.manage(capture.clone());
            let menu = MenuBuilder::new(app).item(&capture).text("settings","Settings…").separator().text("quit","Quit Splice").build()?;
            TrayIconBuilder::new().icon(app.default_window_icon().unwrap().clone()).tooltip("Splice").menu(&menu)
                .on_menu_event(|app,event| match event.id().as_ref() {"capture"=>start(app),"settings"=>{ if let Err(e) = settings::open(app) { app.dialog().message(e).title("Splice").show(|_| {}); } },"quit"=>app.exit(0),_=>{}}).build(app)?;
            if let Err(e) = settings::init(app.handle()) {
                app.dialog().message(format!("The capture shortcut is unavailable ({e}). Choose Capture region from the Splice menu, or pick another shortcut in Settings.")).show(|_| {});
            }
            Ok(())
        }).run(tauri::generate_context!()).expect("Splice could not start");
}

#[cfg(test)]
mod tests {
    use super::*;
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
