use super::{error, open::name, platform, settings};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use tauri::{
    AppHandle, Manager, WebviewWindow, WindowEvent,
    ipc::{InvokeBody, Request, Response},
};
use tauri_plugin_dialog::DialogExt;

struct Capture {
    png: Option<Vec<u8>>,
    /// The app the capture was taken over, which Copy and close goes back to.
    focus: Option<platform::Focus>,
    /// The file automatic saving wrote for this capture.
    saved: Option<PathBuf>,
    /// The image file this editor was opened on, which is not a capture: the
    /// screenshot folder gets no copy of it, and it is never written to.
    original: Option<PathBuf>,
}

#[derive(Default)]
pub struct Editors {
    next: AtomicU64,
    captures: Mutex<HashMap<String, Capture>>,
}

pub fn open(app: &AppHandle, png: Vec<u8>, focus: Option<platform::Focus>) -> Result<(), String> {
    let saved = settings::keep(app, &png, None);
    show(
        app,
        Capture {
            png: Some(png),
            focus,
            saved,
            original: None,
        },
    )
}

/// Opens an image file, already read as a PNG.
pub fn open_file(app: &AppHandle, png: Vec<u8>, file: PathBuf) -> Result<(), String> {
    show(
        app,
        Capture {
            png: Some(png),
            focus: None,
            saved: None,
            original: Some(file),
        },
    )
}

fn show(app: &AppHandle, capture: Capture) -> Result<(), String> {
    let editors = app.state::<Editors>();
    let id = editors.next.fetch_add(1, Ordering::Relaxed) + 1;
    let label = format!("editor-{id}");
    let title = match &capture.original {
        Some(file) => format!("Splice — {}", name(file)),
        None => format!("Splice — Capture {id}"),
    };
    editors
        .captures
        .lock()
        .map_err(error)?
        .insert(label.clone(), capture);
    let result = crate::window(app, &label, "editor.html")
        .title(title)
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
    let (focus, saved, original) = window
        .state::<Editors>()
        .captures
        .lock()
        .map_err(error)?
        .get(window.label())
        .map(|entry| (entry.focus, entry.saved.clone(), entry.original.clone()))
        .ok_or("Editor closed")?;
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected PNG data".into());
    };
    let header = |name| {
        let value = request.headers().get(name);
        value.and_then(|v| v.to_str().ok()).unwrap_or("")
    };
    let action = header("x-splice-action");
    // The PNG is only the area that is selected in the picture.
    let part = header("x-splice-part") == "true";
    match action {
        "copy" | "copy-close" => {
            let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
                .map_err(error)?
                .into_rgba8();
            super::copy_image(image)?;
            super::remember(window.app_handle(), bytes.to_vec());
            // The folder gets the annotated image in place of the raw capture,
            // and never a part of it in place of the whole.
            if original.is_none() && !part {
                // The editor stays open, so the next copy replaces this file.
                let kept = settings::keep(window.app_handle(), bytes, saved);
                if let Some(entry) = window
                    .state::<Editors>()
                    .captures
                    .lock()
                    .map_err(error)?
                    .get_mut(window.label())
                {
                    entry.saved = kept.or(entry.saved.take());
                }
            }
            if action == "copy-close" {
                window.close().map_err(error)?;
                if let Some(target) = focus {
                    platform::restore(target);
                }
            }
            Ok(if part {
                "Copied the selected area"
            } else {
                "Copied"
            }
            .into())
        }
        "save" => {
            let (folder, name) = match &original {
                Some(file) => beside(file),
                None => (settings::folder(window.app_handle()), settings::file_name()),
            };
            let mut dialog = window
                .dialog()
                .file()
                .set_file_name(name)
                .add_filter("PNG image", &["png"]);
            if folder.is_dir() {
                dialog = dialog.set_directory(folder);
            }
            let path = dialog.blocking_save_file();
            if let Some(path) = path {
                let path = path.into_path().map_err(error)?;
                if original.is_some_and(|file| same_file(&file, &path)) {
                    return Err("That is the image you opened, which Splice never changes. Save under another name.".into());
                }
                std::fs::write(path, bytes).map_err(error)?;
                super::remember(window.app_handle(), bytes.to_vec());
                Ok("Saved PNG".into())
            } else {
                Ok(String::new())
            }
        }
        _ => Err("Unknown export action".into()),
    }
}

/// Where saving an opened file starts: its own folder, under a PNG name that
/// is free there.
fn beside(file: &Path) -> (PathBuf, String) {
    let folder = file.parent().unwrap_or(Path::new("")).to_path_buf();
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let free = settings::unused_path(&folder, &format!("{stem}.png"));
    (folder, name(&free))
}

/// Whether two paths are one file, however they are spelled. A path with no
/// file yet is no other file.
fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opened_file_is_saved_beside_itself_and_never_over_itself() {
        let folder = tempfile::tempdir().unwrap();
        let photo = folder.path().join("photo.jpg");
        let shot = folder.path().join("shot.png");
        for file in [&photo, &shot] {
            std::fs::write(file, b"1").unwrap();
        }
        let suggested = |name: &str| (folder.path().to_path_buf(), name.to_string());
        assert_eq!(beside(&photo), suggested("photo.png"));
        assert_eq!(beside(&shot), suggested("shot (2).png"));

        assert!(same_file(&shot, &folder.path().join(".").join("shot.png")));
        #[cfg(windows)]
        assert!(same_file(&shot, &folder.path().join("SHOT.PNG")));
        assert!(!same_file(&shot, &photo));
        assert!(!same_file(&shot, &folder.path().join("shot (2).png")));
    }
}
