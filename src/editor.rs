use super::{error, platform, settings};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use tauri::{
    AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
    ipc::{InvokeBody, Request, Response},
};
use tauri_plugin_dialog::DialogExt;

struct Capture {
    png: Option<Vec<u8>>,
    focus: Option<platform::Focus>,
    /// The file automatic saving wrote for this capture.
    saved: Option<PathBuf>,
}

#[derive(Default)]
pub struct Editors {
    next: AtomicU64,
    captures: Mutex<HashMap<String, Capture>>,
}

pub fn open(app: &AppHandle, png: Vec<u8>, focus: Option<platform::Focus>) -> Result<(), String> {
    let saved = settings::keep(app, &png, None);
    let editors = app.state::<Editors>();
    let id = editors.next.fetch_add(1, Ordering::Relaxed) + 1;
    let label = format!("editor-{id}");
    editors.captures.lock().map_err(error)?.insert(
        label.clone(),
        Capture {
            png: Some(png),
            focus,
            saved,
        },
    );
    let result = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("editor.html".into()))
        .title(format!("Splice — Capture {id}"))
        .inner_size(980., 700.)
        .min_inner_size(560., 400.)
        .center()
        .build();
    let window = match result {
        Ok(window) => window,
        Err(e) => {
            editors.captures.lock().map_err(error)?.remove(&label);
            return Err(error(e));
        }
    };
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event {
            handle
                .state::<Editors>()
                .captures
                .lock()
                .unwrap()
                .remove(&label);
        }
    });
    window.set_focus().map_err(error)
}

#[tauri::command]
pub fn editor_image(window: WebviewWindow) -> Result<Response, String> {
    let editors = window.state::<Editors>();
    let bytes = editors
        .captures
        .lock()
        .map_err(error)?
        .get_mut(window.label())
        .and_then(|entry| entry.png.take())
        .ok_or("This capture is unavailable")?;
    Ok(Response::new(bytes))
}

#[tauri::command]
pub async fn export_image(window: WebviewWindow, request: Request<'_>) -> Result<String, String> {
    let (focus, saved) = window
        .state::<Editors>()
        .captures
        .lock()
        .map_err(error)?
        .get(window.label())
        .map(|entry| (entry.focus, entry.saved.clone()))
        .ok_or("Editor closed")?;
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected PNG data".into());
    };
    let action = request
        .headers()
        .get("x-splice-action")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    match action {
        "copy" => {
            let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
                .map_err(error)?
                .into_rgba8();
            super::copy_image(image)?;
            super::remember(window.app_handle(), bytes.to_vec());
            // The folder gets the annotated image in place of the raw capture.
            settings::keep(window.app_handle(), bytes, saved);
            window.close().map_err(error)?;
            if let Some(target) = focus {
                platform::restore(target);
            }
            Ok("Copied".into())
        }
        "save" => {
            let mut dialog = window
                .dialog()
                .file()
                .set_file_name(settings::file_name())
                .add_filter("PNG image", &["png"]);
            let folder = settings::folder(window.app_handle());
            if folder.is_dir() {
                dialog = dialog.set_directory(folder);
            }
            let path = dialog.blocking_save_file();
            if let Some(path) = path {
                std::fs::write(path.into_path().map_err(error)?, bytes).map_err(error)?;
                super::remember(window.app_handle(), bytes.to_vec());
                Ok("Saved PNG".into())
            } else {
                Ok(String::new())
            }
        }
        _ => Err("Unknown export action".into()),
    }
}
