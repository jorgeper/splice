//! A project keeps original recordings alongside non-destructive track replacements.
use crate::{alert, error, recording, settings};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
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

mod effects;
mod export;
pub mod media;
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
    #[serde(default, rename = "aiOnly")]
    ai_only: bool,
    #[serde(
        default,
        rename = "guideNote",
        skip_serializing_if = "String::is_empty"
    )]
    guide_note: String,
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
    #[serde(default)]
    keys: Vec<Keyframe>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Keyframe {
    at: u32,
    ease: String,
    points: Vec<[u32; 2]>,
    size: u32,
    weight: u32,
    color: String,
}

#[derive(Clone, Deserialize, Serialize)]
struct Effect {
    kind: String,
    start: u32,
    end: u32,
    amount: u32,
}

impl Edit {
    fn output_marks(&self) -> impl Iterator<Item = &Annotation> {
        self.annotations.iter().filter(|mark| !mark.ai_only)
    }
}

fn unity() -> u32 {
    100
}

fn color_valid(color: &str) -> bool {
    color.len() == 7 && color.starts_with('#') && color[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn ffmpeg() -> Command {
    media_command("ffmpeg")
}

fn media_command(name: &str) -> Command {
    #[cfg(target_os = "macos")]
    let executable = ["/opt/homebrew/bin", "/usr/local/bin"]
        .into_iter()
        .map(|p| Path::new(p).join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| name.into());
    #[cfg(windows)]
    let executable = format!("{name}.exe");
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
    #[serde(default, skip_serializing_if = "media::Versions::is_empty")]
    media: media::Versions,
    clips: Vec<Clip>,
    #[serde(default)]
    crop: Crop,
    #[serde(default, rename = "frameCrop")]
    frame_crop: Option<crate::Region>,
    #[serde(default)]
    annotations: Vec<Annotation>,
    #[serde(default = "unity", rename = "micGain")]
    mic_gain: u32,
    #[serde(default = "unity", rename = "systemGain")]
    system_gain: u32,
    #[serde(default)]
    effects: Vec<Effect>,
    #[serde(default)]
    sounds: Vec<Effect>,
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
    #[serde(default)]
    cursor: Vec<[u32; 3]>,
    edit: Edit,
}

impl Project {
    pub fn create(
        folder: &Path,
        frames: u32,
        fps: u32,
        size: (u32, u32),
        [camera, audio, system]: [bool; 3],
        cursor: Vec<[u32; 3]>,
    ) -> Result<PathBuf, String> {
        let path = folder.join(FILE);
        let mut project = Self {
            version: 1,
            cursor,
            frames,
            fps,
            width: size.0,
            height: size.1,
            camera,
            audio,
            system,
            edit: Edit {
                media: Default::default(),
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
                mic_gain: 100,
                system_gain: 100,
                effects: vec![],
                sounds: vec![],
            },
        };
        project.save(&path)?;
        Ok(path)
    }

    fn validate(&self) -> Result<(), String> {
        if !matches!(self.version, 1..=3) || !supported_fps(self.fps) {
            return Err("Unsupported Splice project version or frame rate.".into());
        }
        let edit = &self.edit;
        self.validate_media()?;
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
        if edit.mic_gain > 200
            || edit.system_gain > 200
            || self.cursor.len() > 100_000
            || self.cursor.windows(2).any(|p| p[0][0] >= p[1][0])
            || self
                .cursor
                .iter()
                .any(|&[t, x, y]| t >= self.frames || x >= self.width || y >= self.height)
        {
            return Err("Invalid track gain or cursor positions.".into());
        }
        if edit.effects.len() > 64
            || edit.sounds.len() > 64
            || edit
                .effects
                .iter()
                .chain(&edit.sounds)
                .any(|e| e.start >= e.end || e.end > duration)
            || edit.effects.iter().any(|e| match e.kind.as_str() {
                "zoom" | "follow" => {
                    !(110..=400).contains(&e.amount)
                        || (e.kind == "follow" && self.cursor.is_empty())
                }
                "dissolve" => {
                    e.start == 0
                        || e.amount > 100
                        || edit.effects.iter().any(|other| {
                            !std::ptr::eq(e, other)
                                && other.kind == "dissolve"
                                && other.start < e.end
                                && e.start < other.end
                        })
                }
                "fadeIn" | "fadeOut" | "mono" | "vivid" | "negative" | "blur" | "hue" | "flash" => {
                    e.amount > 100
                }
                _ => true,
            })
            || edit.sounds.iter().any(|e| {
                e.amount > 200
                    || !matches!(
                        e.kind.as_str(),
                        "bell"
                            | "chime"
                            | "shutdown"
                            | "success"
                            | "error"
                            | "coin"
                            | "power"
                            | "laser"
                            | "pop"
                            | "boing"
                            | "horn"
                            | "fart"
                            | "whoosh"
                            | "snare"
                            | "kick"
                            | "clap"
                            | "tick"
                            | "buzzer"
                            | "whistle"
                            | "sparkle"
                    )
            })
        {
            return Err("Invalid video or sound effect.".into());
        }
        if edit.annotations.len() > 32 {
            return Err("A video can have up to 32 annotations.".into());
        }
        for mark in &edit.annotations {
            if mark.start >= mark.end
                || mark.end > duration
                || !(1..=256).contains(&mark.size)
                || !color_valid(&mark.color)
                || mark.keys.len() > 128
                || mark.keys.windows(2).any(|p| p[0].at >= p[1].at)
                || mark.keys.iter().any(|k| {
                    k.at < mark.start
                        || k.at >= mark.end
                        || k.points.len() != mark.points.len()
                        || k.points
                            .iter()
                            .any(|[x, y]| *x > self.width || *y > self.height)
                        || !(1..=256).contains(&k.size)
                        || !(1..=16).contains(&k.weight)
                        || !color_valid(&k.color)
                        || !matches!(
                            k.ease.as_str(),
                            "linear"
                                | "in"
                                | "out"
                                | "smooth"
                                | "sine"
                                | "spring"
                                | "bounce"
                                | "back"
                                | "hold"
                                | "arcUp"
                                | "arcDown"
                                | "fade"
                        )
                        || (matches!(mark.tool, Tool::Redact) && k.ease == "fade")
                })
                || mark.text.chars().count() > 500
                || mark.guide_note.chars().count() > 500
                || (!mark.ai_only && !mark.guide_note.is_empty())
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
                    Tool::Redact => mark.points.len() != 2 || mark.fade || mark.ai_only,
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

    fn tracks(&self) -> impl Iterator<Item = &str> {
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
        let project = Self::read(path)?;
        project.check_sources(path)?;
        Ok(project)
    }

    /// The project as its file has it, whether or not its tracks are there.
    fn read(path: &Path) -> Result<Self, String> {
        if std::fs::metadata(path).map_err(error)?.len() > MAX_BYTES {
            return Err("This project file is too large.".into());
        }
        // In one piece: read through the file itself, each byte is a call to
        // the system, and an hour of pointer positions took most of a second.
        let bytes = std::fs::read(path).map_err(error)?;
        let project: Self =
            serde_json::from_slice(&bytes).map_err(|e| format!("Invalid Splice project: {e}"))?;
        project.validate()?;
        Ok(project)
    }

    fn check_sources(&self, path: &Path) -> Result<(), String> {
        for track in self.sources() {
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
        Ok(())
    }

    fn save(&mut self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let mut tmp =
            NamedTempFile::new_in(path.parent().ok_or("Missing project folder")?).map_err(error)?;
        // Old readers would silently use the wrong media or burn guides into the output.
        self.version = if !self.edit.media.is_empty() {
            3
        } else if self.edit.annotations.iter().any(|m| m.ai_only) {
            2
        } else {
            1
        };
        let bytes = serde_json::to_vec(self).map_err(error)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("Too much drawing data to save this project.".into());
        }
        tmp.write_all(&bytes).map_err(error)?;
        tmp.as_file().sync_all().map_err(error)?;
        tmp.persist(path).map_err(error)?;
        Ok(())
    }
}

#[derive(Default)]
pub struct Projects {
    paths: Mutex<HashMap<String, PathBuf>>,
    uploads: Mutex<HashMap<String, youtube::Prepared>>,
    assets: Mutex<HashMap<String, tempfile::TempDir>>,
    next: AtomicU64,
}

/// Removes what open project windows keep in the temp folder when Splice
/// quits, which closes no window.
pub fn shutdown(app: &AppHandle) {
    if let Ok(mut assets) = app.state::<Projects>().assets.lock() {
        assets.clear();
    }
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
            if let Ok(mut assets) = handle.state::<Projects>().assets.lock() {
                assets.remove(&label);
            }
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
    save_edit(&path(&window)?, edit)
}

fn save_edit(path: &Path, edit: Edit) -> Result<(), String> {
    // The tracks the file names now need not be there, only those of the
    // edit: going back to the recording must work when a replacement is gone.
    let mut project = Project::read(path)?;
    project.edit = edit;
    project.validate_media()?;
    project.check_sources(path)?;
    project.save(path)
}

#[tauri::command]
pub async fn project_reveal(window: WebviewWindow) -> Result<(), String> {
    recording::reveal(&path(&window)?)
}

// Animated patches and synthesized sounds arrive in binary chunks so a long
// animation never has to be held in a single JSON message or JS array.
#[tauri::command]
pub async fn project_asset(
    window: WebviewWindow,
    request: tauri::ipc::Request<'_>,
) -> Result<(), String> {
    use std::io::Write;
    path(&window)?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected binary export data.".into());
    };
    let projects = window.state::<Projects>();
    let mut assets = projects.assets.lock().map_err(error)?;
    if bytes.is_empty() {
        assets.remove(window.label());
        return Ok(());
    }
    let &[slot, append, ref data @ ..] = bytes.as_slice() else {
        return Err("Incomplete export data.".into());
    };
    let folder = match assets.entry(window.label().to_owned()) {
        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
        std::collections::hash_map::Entry::Vacant(e) => {
            e.insert(tempfile::tempdir().map_err(error)?)
        }
    };
    let mut file = File::options()
        .write(true)
        .create(true)
        .append(append != 0)
        .truncate(append == 0)
        .open(folder.path().join(slot.to_string()))
        .map_err(error)?;
    file.write_all(data).map_err(error)
}

#[tauri::command]
pub async fn project_export(
    window: WebviewWindow,
    format: export::Format,
    layers: Vec<export::Layer>,
) -> Result<Option<youtube::Prepared>, String> {
    let path = path(&window)?;
    let assets = window
        .state::<Projects>()
        .assets
        .lock()
        .map_err(error)?
        .remove(window.label());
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
        export::render(
            &project,
            &path,
            &destination,
            format,
            &layers,
            assets.as_ref().map(|dir| dir.path()),
        )?;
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
    let Some(base) = media::base_name(name) else {
        return Response::builder().status(404).body(vec![]).unwrap();
    };
    let file = path
        .map(|p| p.with_file_name(name))
        .filter(|p| p.symlink_metadata().is_ok_and(|m| m.is_file()))
        .and_then(|p| File::open(p).ok());
    let Some(file) = file else {
        return Response::builder().status(404).body(vec![]).unwrap();
    };
    read_range(file, &request, base)
        .unwrap_or_else(|_| Response::builder().status(500).body(vec![]).unwrap())
}

fn read_range(
    mut file: File,
    request: &Request<Vec<u8>>,
    name: &str,
) -> std::io::Result<Response<Vec<u8>>> {
    let length = file.metadata()?.len();
    let mut response = Response::builder()
        .header("Access-Control-Allow-Origin", "*")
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
