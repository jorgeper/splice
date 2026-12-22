//! A project owns fixed, local source tracks. Only the edit list changes on save.
use crate::{alert, error, recording, settings};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use tauri::{
    AppHandle, Manager, UriSchemeContext, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent, Wry,
    http::{Request, Response},
};
use tauri_plugin_dialog::DialogExt;
use tempfile::NamedTempFile;

mod export;
mod overview;
#[cfg(test)]
mod tests;
pub mod youtube;

pub fn supported_fps(fps: u32) -> bool {
    matches!(fps, 20 | 30 | 60)
}
pub const SCREEN: &str = "screen.mp4";
pub const CAMERA: &str = "camera.mp4";
pub const SYSTEM: &str = "system.m4a";
pub const AUDIO: &str = "audio.m4a";
const FILE: &str = "project.splice";
const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
struct Crop {
    left: u32,
    right: u32,
    top: u32,
    bottom: u32,
}

impl Default for Crop {
    fn default() -> Self {
        Self {
            left: 0,
            right: 100,
            top: 0,
            bottom: 100,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Tool {
    Arrow,
    Box,
    Pen,
    Text,
    Highlight,
    Redact,
    Step,
}

#[derive(Clone, Deserialize, Serialize)]
struct Appearance {
    weight: u32,
    style: String,
    smooth: bool,
    shape: String,
    brush: String,
    ends: String,
    number: Option<u64>,
}

impl Appearance {
    fn valid(&self) -> bool {
        (1..=16).contains(&self.weight)
            && matches!(self.style.as_str(), "solid" | "dashed" | "dotted")
            && matches!(self.shape.as_str(), "classic" | "block" | "tapered")
            && matches!(
                self.brush.as_str(),
                "ink" | "pencil" | "calligraphy" | "fountain" | "fineliner"
            )
            && matches!(self.ends.as_str(), "tip" | "both" | "none")
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Annotation {
    tool: Tool,
    start: u32,
    end: u32,
    color: String,
    size: u32,
    points: Vec<[u32; 2]>,
    text: String,
    fade: bool,
    #[serde(default)]
    appearance: Option<Appearance>,
}

pub fn ffmpeg() -> Command {
    #[cfg(target_os = "macos")]
    let executable = ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .unwrap_or("ffmpeg");
    #[cfg(windows)]
    let executable = "ffmpeg.exe";
    let mut command = Command::new(executable);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    command.arg("-hide_banner");
    command
}

pub fn unavailable(e: std::io::Error) -> String {
    format!("Could not start FFmpeg ({e}). Install FFmpeg with H.264 support and restart Splice.")
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Clip {
    // Half-open ranges in original screen frames, not seconds on the edited timeline.
    start: u32,
    end: u32,
    muted: bool,
    #[serde(default, rename = "systemMuted")]
    system_muted: bool,
    hidden: bool,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Edit {
    clips: Vec<Clip>,
    #[serde(default)]
    crop: Crop,
    #[serde(default, rename = "frameCrop")]
    frame_crop: Option<crate::Region>,
    #[serde(default)]
    annotations: Vec<Annotation>,
    // Percent of the available travel, so even a resized camera stays inside the image.
    x: u32,
    y: u32,
    size: u32,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Project {
    version: u32,
    frames: u32,
    fps: u32,
    width: u32,
    height: u32,
    camera: bool,
    audio: bool,
    #[serde(default)]
    system: bool,
    edit: Edit,
}

impl Project {
    pub fn create(
        folder: &Path,
        frames: u32,
        fps: u32,
        size: (u32, u32),
        camera: bool,
        audio: bool,
        system: bool,
    ) -> Result<PathBuf, String> {
        let path = folder.join(FILE);
        let project = Self {
            version: 1,
            frames,
            fps,
            width: size.0,
            height: size.1,
            camera,
            audio,
            system,
            edit: Edit {
                clips: vec![Clip {
                    start: 0,
                    end: frames,
                    muted: false,
                    system_muted: false,
                    hidden: false,
                }],
                x: 97,
                y: 97,
                size: 25,
                crop: Crop::default(),
                frame_crop: None,
                annotations: vec![],
            },
        };
        project.save(&path)?;
        Ok(path)
    }

    fn validate(&self) -> Result<(), String> {
        if self.version != 1 || !supported_fps(self.fps) {
            return Err("Unsupported Splice project version or frame rate.".into());
        }
        let edit = &self.edit;
        if let Some(r) = edit.frame_crop
            && (r.width < 2
                || r.height < 2
                || [r.x, r.y, r.width, r.height].iter().any(|n| n % 2 != 0)
                || r.x.saturating_add(r.width) > self.width
                || r.y.saturating_add(r.height) > self.height)
        {
            return Err("Invalid video crop.".into());
        }
        let crop = &edit.crop;
        if crop.right > 100
            || crop.bottom > 100
            || crop.right.saturating_sub(crop.left) < 15
            || crop.bottom.saturating_sub(crop.top) < 15
        {
            return Err("Invalid webcam crop.".into());
        }
        if ![self.width, self.height]
            .into_iter()
            .all(|n| (2..=16384).contains(&n) && n % 2 == 0)
            || edit.x > 100
            || edit.y > 100
            || !(10..=75).contains(&edit.size)
            || edit.clips.is_empty()
            || edit.clips.len() > 256
        {
            return Err("Invalid video size, camera placement or clip count (1–256).".into());
        }
        let mut previous = 0;
        let mut duration = 0;
        for clip in &edit.clips {
            if clip.start < previous || clip.start >= clip.end || clip.end > self.frames {
                return Err("Invalid or overlapping clip range.".into());
            }
            previous = clip.end;
            duration += clip.end - clip.start;
        }
        if edit.annotations.len() > 32 {
            return Err("A video can have up to 32 annotations.".into());
        }
        for mark in &edit.annotations {
            if mark.start >= mark.end
                || mark.end > duration
                || !(1..=256).contains(&mark.size)
                || mark.color.len() != 7
                || !mark.color.starts_with('#')
                || !mark.color[1..].bytes().all(|b| b.is_ascii_hexdigit())
                || mark.text.chars().count() > 500
                || mark.appearance.as_ref().is_some_and(|a| !a.valid())
                || match mark.tool {
                    Tool::Text => mark.points.len() != 1 || mark.text.trim().is_empty(),
                    Tool::Step => {
                        mark.points.len() != 1
                            || !matches!(
                                mark.appearance.as_ref().and_then(|a| a.number),
                                Some(1..=9_007_199_254_740_991)
                            )
                    }
                    Tool::Redact => mark.points.len() != 2 || mark.fade,
                    Tool::Arrow | Tool::Box | Tool::Highlight => mark.points.len() != 2,
                    Tool::Pen => !(1..=2048).contains(&mark.points.len()),
                }
                || mark
                    .points
                    .iter()
                    .any(|[x, y]| *x > self.width || *y > self.height)
            {
                return Err("Invalid video annotation or time range.".into());
            }
        }
        Ok(())
    }

    fn tracks(&self) -> impl Iterator<Item = &'static str> {
        [
            Some(SCREEN),
            self.camera.then_some(CAMERA),
            self.audio.then_some(AUDIO),
            self.system.then_some(SYSTEM),
        ]
        .into_iter()
        .flatten()
    }

    fn load(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(error)?;
        if file.metadata().map_err(error)?.len() > MAX_BYTES {
            return Err("This project file is too large.".into());
        }
        let project: Self =
            serde_json::from_reader(file).map_err(|e| format!("Invalid Splice project: {e}"))?;
        project.validate()?;
        for track in project.tracks() {
            if !path
                .with_file_name(track)
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
            {
                return Err(format!(
                    "Missing or invalid {track}. Keep all tracks beside the project file."
                ));
            }
        }
        Ok(project)
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let mut tmp =
            NamedTempFile::new_in(path.parent().ok_or("Missing project folder")?).map_err(error)?;
        serde_json::to_writer(&mut tmp, self).map_err(error)?;
        if tmp.as_file().metadata().map_err(error)?.len() > MAX_BYTES {
            return Err("Too much drawing data to save this project.".into());
        }
        tmp.as_file().sync_all().map_err(error)?;
        tmp.persist(path).map_err(error)?;
        Ok(())
    }
}

#[derive(Default)]
pub struct Projects {
    paths: Mutex<HashMap<String, PathBuf>>,
    uploads: Mutex<HashMap<String, youtube::Prepared>>,
    next: AtomicU64,
}

fn path(window: &WebviewWindow) -> Result<PathBuf, String> {
    window
        .state::<Projects>()
        .paths
        .lock()
        .map_err(error)?
        .get(window.label())
        .cloned()
        .ok_or_else(|| "This project is no longer open.".into())
}

pub fn pick(app: &AppHandle) {
    let handle = app.clone();
    app.dialog()
        .file()
        .set_directory(settings::folder(app))
        .add_filter("Splice video project", &["splice"])
        .pick_file(move |chosen| {
            if let Some(file) = chosen {
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) = file
                        .into_path()
                        .map_err(error)
                        .and_then(|p| open(&handle, p))
                    {
                        alert(&handle, e);
                    }
                });
            }
        });
}

pub fn open(app: &AppHandle, path: PathBuf) -> Result<(), String> {
    let path = path.canonicalize().map_err(error)?;
    if path.extension().and_then(|s| s.to_str()) != Some("splice") {
        return Err("Choose a .splice project file.".into());
    }
    Project::load(&path)?;
    let projects = app.state::<Projects>();
    let label = format!("project-{}", projects.next.fetch_add(1, Ordering::Relaxed));
    {
        let mut paths = projects.paths.lock().map_err(error)?;
        if let Some((existing, _)) = paths.iter().find(|(_, p)| **p == path) {
            let existing = existing.clone();
            drop(paths);
            let window = app
                .get_webview_window(&existing)
                .ok_or("Project is opening.")?;
            window.unminimize().map_err(error)?;
            return window.set_focus().map_err(error);
        }
        paths.insert(label.clone(), path.clone());
    }
    let name = path
        .parent()
        .and_then(Path::file_name)
        .unwrap_or_default()
        .to_string_lossy();
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("project.html".into()))
        .title(format!("Splice — {name}"))
        .inner_size(1080., 760.)
        .min_inner_size(760., 540.)
        .center()
        .build()
        .map_err(|e| {
            if let Ok(mut paths) = projects.paths.lock() {
                paths.remove(&label);
            }
            error(e)
        })?;
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event
            && let Ok(mut paths) = handle.state::<Projects>().paths.lock()
        {
            paths.remove(&label);
            if let Ok(mut uploads) = handle.state::<Projects>().uploads.lock() {
                uploads.remove(&label);
            }
        }
    });
    window.set_focus().map_err(error)
}

#[tauri::command]
pub async fn project_info(window: WebviewWindow) -> Result<Project, String> {
    Project::load(&path(&window)?)
}

#[tauri::command]
pub async fn project_overview(
    window: WebviewWindow,
    track: String,
) -> Result<tauri::ipc::Response, String> {
    let path = path(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let project = Project::load(&path)?;
        overview::render(&project, &path, &track).map(tauri::ipc::Response::new)
    })
    .await
    .map_err(error)?
}

#[tauri::command]
pub async fn project_save(window: WebviewWindow, edit: Edit) -> Result<(), String> {
    let path = path(&window)?;
    let mut project = Project::load(&path)?;
    project.edit = edit;
    project.save(&path)
}

#[tauri::command]
pub async fn project_reveal(window: WebviewWindow) -> Result<(), String> {
    recording::reveal(&path(&window)?)
}

#[tauri::command]
pub async fn project_export(
    window: WebviewWindow,
    format: export::Format,
    layers: Vec<export::Layer>,
) -> Result<Option<youtube::Prepared>, String> {
    let path = path(&window)?;
    let ext = format.extension();
    let label = match format {
        export::Format::Mp4 | export::Format::Master | export::Format::Youtube(_) => "MP4",
        export::Format::Webm => "WebM",
        export::Format::Gif => "Animated GIF",
    };
    let suffix = match format {
        export::Format::Youtube(p) => format!(
            " - {} {}p",
            if p.short { "Short" } else { "YouTube" },
            p.quality
        ),
        export::Format::Master => " - High quality".to_owned(),
        _ => String::new(),
    };
    let Some(selected) = window
        .dialog()
        .file()
        .set_directory(settings::folder(window.app_handle()))
        .set_file_name(format!(
            "{}{suffix}.{}",
            settings::recording_name().trim_end_matches(".gif"),
            ext
        ))
        .add_filter(label, &[ext])
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let destination = selected.into_path().map_err(error)?;
    if !destination
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    {
        return Err(format!("Choose a .{ext} file."));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let project = Project::load(&path)?;
        export::render(&project, &path, &destination, format, &layers)?;
        if matches!(format, export::Format::Youtube(_)) {
            youtube::Prepared::remember(&window, destination).map(Some)
        } else {
            youtube::Prepared::new(destination).map(Some)
        }
    })
    .await
    .map_err(error)?
}

// Only serve fixed track names for the requesting editor. Native video players
// use byte ranges to seek without loading the whole recording into memory.
pub fn stream(ctx: UriSchemeContext<'_, Wry>, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let projects = ctx.app_handle().state::<Projects>();
    let path = projects
        .paths
        .lock()
        .ok()
        .and_then(|p| p.get(ctx.webview_label()).cloned());
    let name = request.uri().path().trim_start_matches('/');
    let file = path
        .filter(|_| matches!(name, SCREEN | CAMERA | AUDIO | SYSTEM))
        .map(|p| p.with_file_name(name))
        .filter(|p| p.symlink_metadata().is_ok_and(|m| m.is_file()))
        .and_then(|p| File::open(p).ok());
    let Some(file) = file else {
        return Response::builder().status(404).body(vec![]).unwrap();
    };
    read_range(file, &request, name)
        .unwrap_or_else(|_| Response::builder().status(500).body(vec![]).unwrap())
}

fn read_range(
    mut file: File,
    request: &Request<Vec<u8>>,
    name: &str,
) -> std::io::Result<Response<Vec<u8>>> {
    let length = file.metadata()?.len();
    let mut response = Response::builder()
        .header("Accept-Ranges", "bytes")
        .header("Cache-Control", "no-store")
        .header(
            "Content-Type",
            if matches!(name, AUDIO | SYSTEM) {
                "audio/mp4"
            } else {
                "video/mp4"
            },
        );
    let range = request.headers().get("Range");
    let mut count = length;
    if let Some(range) = range {
        let parsed = range
            .to_str()
            .ok()
            .and_then(|s| s.strip_prefix("bytes="))
            .and_then(|s| s.split_once('-'))
            .and_then(|(a, b)| {
                let start = a.parse::<u64>().ok()?;
                let last = length.checked_sub(1)?;
                let end = if b.is_empty() {
                    last
                } else {
                    b.parse::<u64>().ok()?.min(last)
                };
                (start <= end).then_some((start, end))
            });
        let Some((start, end)) = parsed else {
            return Ok(response
                .status(416)
                .header("Content-Range", format!("bytes */{length}"))
                .body(vec![])
                .unwrap());
        };
        count = (end - start + 1).min(2 * 1024 * 1024);
        file.seek(SeekFrom::Start(start))?;
        response = response.status(206).header(
            "Content-Range",
            format!("bytes {start}-{}/{length}", start + count - 1),
        );
    }
    let mut data = Vec::new();
    if request.method() != "HEAD" {
        file.take(count).read_to_end(&mut data)?;
    }
    Ok(response.header("Content-Length", count).body(data).unwrap())
}
