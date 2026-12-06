use super::{error, platform};
use std::collections::HashMap;
use std::io::Cursor;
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
}

#[derive(Default)]
pub struct Editors {
    next: AtomicU64,
    captures: Mutex<HashMap<String, Capture>>,
}

pub fn open(
    app: &AppHandle,
    image: image::RgbaImage,
    focus: Option<platform::Focus>,
) -> Result<(), String> {
    let mut png = Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(error)?;
    let editors = app.state::<Editors>();
    let id = editors.next.fetch_add(1, Ordering::Relaxed) + 1;
    let label = format!("editor-{id}");
    editors.captures.lock().map_err(error)?.insert(
        label.clone(),
        Capture {
            png: Some(png.into_inner()),
            focus,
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
    let focus = window
        .state::<Editors>()
        .captures
        .lock()
        .map_err(error)?
        .get(window.label())
        .ok_or("Editor closed")?
        .focus;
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
            arboard::Clipboard::new()
                .map_err(error)?
                .set_image(arboard::ImageData {
                    width: image.width() as usize,
                    height: image.height() as usize,
                    bytes: image.into_raw().into(),
                })
                .map_err(error)?;
            window.close().map_err(error)?;
            if let Some(target) = focus {
                platform::restore(target);
            }
            Ok("Copied".into())
        }
        "save" => {
            let path = window
                .dialog()
                .file()
                .set_file_name("Splice capture.png")
                .add_filter("PNG image", &["png"])
                .blocking_save_file();
            if let Some(path) = path {
                std::fs::write(path.into_path().map_err(error)?, bytes).map_err(error)?;
                Ok("Saved PNG".into())
            } else {
                Ok(String::new())
            }
        }
        _ => Err("Unknown export action".into()),
    }
}
