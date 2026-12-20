//! Recording a region of the screen as an animated GIF.
//!
//! A recording starts from the capture overlay, runs with a small bar of
//! controls beside the selected area, and opens in a window of its own when
//! it stops, the way a screenshot opens in the editor.
use super::{Bounds, Region, Session, crop, error, platform, settings};
use image::{
    Delay, Frame, RgbaImage,
    codecs::gif::{GifEncoder, Repeat},
};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs::File,
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
    ipc::Response,
};
use tauri_plugin_dialog::DialogExt;
use tempfile::NamedTempFile;

const FPS: u32 = 10;
const MAX_EDGE: u32 = 1280;
/// The window with the timer and Stop button.
const CONTROLS: &str = "recorder";
/// Space between the selected area and the recording controls, in display units.
const GAP: f64 = 12.;

struct Clip {
    file: NamedTempFile,
    width: u32,
    height: u32,
    duration: Duration,
}
struct Run {
    stop: Arc<AtomicBool>,
    started: Instant,
    worker: JoinHandle<Result<Clip, String>>,
    focus: Option<platform::Focus>,
}
#[derive(Default)]
enum Recording {
    #[default]
    Idle,
    Starting,
    Active(Run),
    Finishing,
}
/// A finished recording, shown in its own window.
struct Video {
    clip: Clip,
    focus: Option<platform::Focus>,
    /// Where the person saved it, or where automatic saving put it.
    saved: Option<PathBuf>,
}
#[derive(Default)]
pub struct Store {
    state: Mutex<Recording>,
    next: AtomicU64,
    videos: Mutex<HashMap<String, Video>>,
}
fn store(app: &AppHandle) -> &Store {
    app.state::<Store>().inner()
}
fn state(app: &AppHandle) -> MutexGuard<'_, Recording> {
    store(app)
        .state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
fn milliseconds(duration: Duration) -> u64 {
    duration.as_millis().min(u64::MAX as u128) as u64
}
/// A recording is starting, running or being finished.
pub fn capturing(app: &AppHandle) -> bool {
    !matches!(*state(app), Recording::Idle)
}
pub fn active(app: &AppHandle) -> bool {
    matches!(*state(app), Recording::Active(_))
}
fn join(worker: JoinHandle<Result<Clip, String>>) -> Result<Clip, String> {
    worker
        .join()
        .map_err(|_| "The recording stopped unexpectedly.".to_string())?
}

fn controls(app: &AppHandle) -> Result<WebviewWindow, String> {
    let window = WebviewWindowBuilder::new(app, CONTROLS, WebviewUrl::App("recorder.html".into()))
        .title("Splice — Recording")
        .inner_size(220., 48.)
        .resizable(false)
        .decorations(false)
        .shadow(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build()
        .map_err(error)?;
    platform::exclude_recording(&window)?;
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            let (busy, running) = {
                let state = state(&handle);
                (
                    !matches!(*state, Recording::Idle),
                    matches!(*state, Recording::Active(_)),
                )
            };
            // Closing the controls (Alt+F4) stops the recording instead of losing it.
            if busy {
                api.prevent_close();
            }
            if running {
                stop(&handle);
            }
        }
    });
    Ok(window)
}
/// Where the controls go: centred under the selected area, above it when there
/// is no room below, and inside its bottom edge when there is no room for
/// either. Display units, the same as `bounds`; `size` is the controls' size.
fn controls_position(
    bounds: Bounds,
    image: (u32, u32),
    region: Region,
    size: (f64, f64),
) -> (f64, f64) {
    let scale = f64::from(bounds.width) / f64::from(image.0.max(1));
    let (left, top) = (f64::from(bounds.x), f64::from(bounds.y));
    let (right, bottom) = (
        left + f64::from(bounds.width),
        top + f64::from(bounds.height),
    );
    let x0 = left + f64::from(region.x) * scale;
    let y0 = top + f64::from(region.y) * scale;
    let x1 = x0 + f64::from(region.width) * scale;
    let y1 = y0 + f64::from(region.height) * scale;
    let (width, height) = size;
    let x = ((x0 + x1 - width) / 2.).clamp(left + GAP, (right - width - GAP).max(left + GAP));
    let y = if y1 + GAP + height <= bottom - GAP {
        y1 + GAP
    } else if y0 - GAP - height >= top + GAP {
        y0 - GAP - height
    } else {
        (y1 - GAP - height).max(top + GAP)
    };
    (x, y)
}
fn place_controls(
    window: &WebviewWindow,
    bounds: Bounds,
    image: (u32, u32),
    region: Region,
) -> Result<(), String> {
    let size = window.outer_size().map_err(error)?;
    // Monitor bounds are points on a Mac and physical pixels on Windows.
    let scale = if cfg!(target_os = "macos") {
        window.scale_factor().map_err(error)?
    } else {
        1.
    };
    let (x, y) = controls_position(
        bounds,
        image,
        region,
        (
            f64::from(size.width) / scale,
            f64::from(size.height) / scale,
        ),
    );
    if cfg!(target_os = "macos") {
        window.set_position(tauri::LogicalPosition::new(x, y))
    } else {
        window.set_position(tauri::PhysicalPosition::new(
            x.round() as i32,
            y.round() as i32,
        ))
    }
    .map_err(error)
}

#[tauri::command]
pub async fn recording_start(
    window: WebviewWindow,
    session: State<'_, Session>,
    region: Region,
) -> Result<(), String> {
    if window.label() != "capture" {
        return Err("Recording must start from a screen selection.".into());
    }
    let app = window.app_handle().clone();
    {
        let mut state = state(&app);
        if !matches!(*state, Recording::Idle) {
            return Err("A recording is already in progress.".into());
        }
        *state = Recording::Starting;
    }
    let taken = session.lock().map_err(error).map(|mut shot| shot.take());
    let (focus, result) = match taken {
        Ok(Some(shot)) => {
            let focus = shot.focus;
            (focus, launch(&app, &window, shot, region).await)
        }
        Ok(None) => (None, Err("Capture expired".to_string())),
        Err(problem) => (None, Err(problem)),
    };
    match result {
        Ok(run) => {
            *state(&app) = Recording::Active(run);
            super::set_record_item(&app, true);
            Ok(())
        }
        Err(problem) => {
            *state(&app) = Recording::Idle;
            if let Some(controls) = app.get_webview_window(CONTROLS) {
                let _ = controls.destroy();
            }
            let _ = window.hide();
            if let Some(focus) = focus {
                platform::restore(focus);
            }
            Err(problem)
        }
    }
}
async fn launch(
    app: &AppHandle,
    window: &WebviewWindow,
    shot: super::Shot,
    region: Region,
) -> Result<Run, String> {
    crop(&shot.image, region)?;
    let dimensions = shot.image.dimensions();
    window.hide().map_err(error)?;
    let controls = controls(app)?;
    place_controls(&controls, shot.bounds, dimensions, region)?;
    controls.show().map_err(error)?;
    if let Some(focus) = shot.focus {
        platform::restore(focus);
    }
    let folder = app.path().app_cache_dir().map_err(error)?;
    std::fs::create_dir_all(&folder).map_err(error)?;
    let file = NamedTempFile::new_in(folder).map_err(error)?;
    let (monitor, focus) = (shot.monitor_id, shot.focus);
    drop(shot);
    tauri::async_runtime::spawn_blocking(move || begin(monitor, dimensions, focus, region, file))
        .await
        .map_err(error)?
}

/// Ends the running recording and opens it once its last frame is written.
pub fn stop(app: &AppHandle) {
    let run = {
        let mut state = state(app);
        if !matches!(*state, Recording::Active(_)) {
            return;
        }
        let Recording::Active(run) = std::mem::replace(&mut *state, Recording::Finishing) else {
            unreachable!()
        };
        run
    };
    run.stop.store(true, Ordering::Release);
    let app = app.clone();
    thread::spawn(move || {
        let Run { worker, focus, .. } = run;
        let result = join(worker);
        *state(&app) = Recording::Idle;
        super::set_record_item(&app, false);
        if let Some(controls) = app.get_webview_window(CONTROLS) {
            let _ = controls.destroy();
        }
        if let Err(problem) = result.and_then(|clip| open(&app, clip, focus)) {
            super::alert(&app, problem);
        }
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    phase: &'static str,
    elapsed_ms: u64,
}
#[tauri::command]
pub async fn recording_status(app: AppHandle) -> Result<Status, String> {
    let (status, failed) = {
        let state = state(&app);
        let status = match &*state {
            Recording::Idle => ("idle", 0),
            Recording::Starting => ("starting", 0),
            Recording::Active(run) => ("recording", milliseconds(run.started.elapsed())),
            Recording::Finishing => ("finishing", 0),
        };
        let failed = matches!(&*state, Recording::Active(run) if run.worker.is_finished());
        (status, failed)
    };
    // The recorder gave up by itself, say because the display went away.
    if failed {
        stop(&app);
    }
    Ok(Status {
        phase: status.0,
        elapsed_ms: status.1,
    })
}
#[tauri::command]
pub async fn recording_stop(app: AppHandle) -> Result<(), String> {
    stop(&app);
    Ok(())
}

fn prepare(
    frame: xcap::Frame,
    region: Region,
    dimensions: (u32, u32),
) -> Result<RgbaImage, String> {
    if (frame.width, frame.height) != dimensions {
        return Err(
            "The display changed size during recording. Please select the area again.".into(),
        );
    }
    let image = RgbaImage::from_raw(frame.width, frame.height, frame.raw)
        .ok_or("Invalid recording frame")?;
    let image = crop(&image, region)?;
    if image.width().max(image.height()) > MAX_EDGE {
        Ok(image::DynamicImage::ImageRgba8(image)
            .resize(MAX_EDGE, MAX_EDGE, image::imageops::FilterType::Triangle)
            .into_rgba8())
    } else {
        Ok(image)
    }
}
struct Captured {
    frame: xcap::Frame,
    at: Duration,
}
fn begin(
    monitor_id: u32,
    dimensions: (u32, u32),
    focus: Option<platform::Focus>,
    region: Region,
    file: NamedTempFile,
) -> Result<Run, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let (ready_sender, ready) = mpsc::sync_channel::<Result<Instant, String>>(1);
    let worker = thread::spawn(move || {
        // Native capture objects (including macOS Objective-C objects) stay
        // on the thread that creates them; only RGBA frames cross threads.
        let source = (|| {
            let mut selected = None;
            for monitor in xcap::Monitor::all().map_err(error)? {
                if monitor.id().map_err(error)? == monitor_id {
                    selected = Some(monitor);
                    break;
                }
            }
            let monitor = selected.ok_or("The selected display is no longer available.")?;
            let options = xcap::VideoRecorderOptions::default()
                .fps(FPS)
                .captures_cursor(false)
                .excludes_own_windows(true);
            let (recorder, frames) = monitor
                .video_recorder_with_options(options)
                .map_err(error)?;
            recorder.start().map_err(error)?;
            let first = frames
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| {
                    "No recording frame arrived. Check screen capture permissions and try again."
                        .to_string()
                })
                .and_then(|frame| prepare(frame, region, dimensions));
            let first = match first {
                Ok(first) => first,
                Err(problem) => {
                    drop(frames);
                    recorder.stop().map_err(error)?;
                    return Err(problem);
                }
            };
            Ok::<_, String>((recorder, frames, first))
        })();
        let (recorder, frames, first) = match source {
            Ok(source) => source,
            Err(problem) => {
                let _ = ready_sender.send(Err(problem.clone()));
                return Err(problem);
            }
        };
        let started = Instant::now();
        if ready_sender.send(Ok(started)).is_err() {
            drop(frames);
            recorder.stop().map_err(error)?;
            return Err("Recording was canceled before it could start.".into());
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        let reading = stopping.clone();
        // Keep capture independent of compression, with at most one full-size
        // frame queued for the encoder.
        let reader = thread::spawn(move || {
            while !reading.load(Ordering::Acquire) {
                match frames.recv_timeout(Duration::from_millis(100)) {
                    Ok(mut frame) => {
                        while let Ok(newer) = frames.try_recv() {
                            frame = newer;
                        }
                        match sender.try_send(Captured {
                            frame,
                            at: started.elapsed(),
                        }) {
                            Ok(()) | Err(TrySendError::Full(_)) => {}
                            Err(TrySendError::Disconnected(_)) => break,
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        let result = encode(
            file, first, receiver, &stopping, started, region, dimensions,
        );
        stopping.store(true, Ordering::Release);
        let read_result = reader
            .join()
            .map_err(|_| "The capture worker stopped unexpectedly.".to_string());
        let stop_result = recorder.stop().map_err(error);
        read_result?;
        stop_result?;
        result
    });
    let started = match ready.recv() {
        Ok(Ok(started)) => started,
        Ok(Err(_)) | Err(_) => {
            return match join(worker) {
                Err(problem) => Err(problem),
                Ok(_) => Err("Recording stopped before it could start.".into()),
            };
        }
    };
    Ok(Run {
        stop,
        started,
        worker,
        focus,
    })
}
fn encode(
    mut file: NamedTempFile,
    first: RgbaImage,
    frames: Receiver<Captured>,
    stop: &AtomicBool,
    started: Instant,
    region: Region,
    dimensions: (u32, u32),
) -> Result<Clip, String> {
    let (width, height) = first.dimensions();
    let mut writer = BufWriter::new(file.as_file_mut());
    let mut encoder = GifEncoder::new_with_speed(&mut writer, 10);
    encoder.set_repeat(Repeat::Infinite).map_err(error)?;
    let mut pending = first;
    let mut pending_at = Duration::ZERO;
    while !stop.load(Ordering::Acquire) {
        match frames.recv_timeout(Duration::from_millis(100)) {
            Ok(captured) => {
                let next = prepare(captured.frame, region, dimensions)?;
                write_frame(
                    &mut encoder,
                    pending,
                    captured.at.saturating_sub(pending_at),
                )?;
                pending = next;
                pending_at = captured.at;
            }
            // Static desktops may not deliver new frames. Hold the last frame
            // until the next change or the user's Stop.
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                if !stop.load(Ordering::Acquire) {
                    return Err(
                        "The display stopped recording before the clip was finished.".into(),
                    );
                }
            }
        }
    }
    let duration = started.elapsed().max(Duration::from_millis(10));
    write_frame(&mut encoder, pending, duration.saturating_sub(pending_at))?;
    drop(encoder);
    writer.flush().map_err(error)?;
    drop(writer);
    file.as_file().sync_all().map_err(error)?;
    Ok(Clip {
        file,
        width,
        height,
        duration,
    })
}
fn write_frame(
    encoder: &mut GifEncoder<impl Write>,
    image: RgbaImage,
    duration: Duration,
) -> Result<(), String> {
    let delay = milliseconds(duration).clamp(10, u32::MAX as u64) as u32;
    encoder
        .encode_frame(Frame::from_parts(
            image,
            0,
            0,
            Delay::from_numer_denom_ms(delay, 1),
        ))
        .map_err(error)
}

/// Copies a finished clip to `path`, which is replaced only once the copy is whole.
fn write_copy(mut source: File, path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or("Choose a folder to save the recording in.")?;
    let mut destination = NamedTempFile::new_in(parent).map_err(error)?;
    std::io::copy(&mut source, destination.as_file_mut()).map_err(error)?;
    destination.as_file().sync_all().map_err(error)?;
    destination.persist(path).map_err(error)?;
    Ok(())
}
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Opens a finished recording in a window of its own, like the screenshot editor.
fn open(app: &AppHandle, clip: Clip, focus: Option<platform::Focus>) -> Result<(), String> {
    let saved = if settings::current(app).auto_save {
        let folder = settings::folder(app);
        let result = clip.file.reopen().map_err(error).and_then(|source| {
            std::fs::create_dir_all(&folder).map_err(error)?;
            let path = settings::unused_path(&folder, &settings::recording_name());
            write_copy(source, &path).map(|_| path)
        });
        match result {
            Ok(path) => Some(path),
            Err(e) => {
                super::alert(
                    app,
                    format!(
                        "Splice could not save this recording automatically ({e}). Check the screenshot folder in Settings."
                    ),
                );
                None
            }
        }
    } else {
        None
    };
    let videos = &store(app).videos;
    let id = store(app).next.fetch_add(1, Ordering::Relaxed) + 1;
    let label = format!("video-{id}");
    videos
        .lock()
        .map_err(error)?
        .insert(label.clone(), Video { clip, focus, saved });
    let result = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("video.html".into()))
        .title(format!("Splice — Recording {id}"))
        .inner_size(980., 700.)
        .min_inner_size(560., 400.)
        .center()
        .build();
    let window = match result {
        Ok(window) => window,
        Err(e) => {
            videos.lock().map_err(error)?.remove(&label);
            return Err(error(e));
        }
    };
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event
            && let Ok(mut videos) = store(&handle).videos.lock()
        {
            videos.remove(&label);
        }
    });
    window.set_focus().map_err(error)
}
fn with_video<T>(
    window: &WebviewWindow,
    read: impl FnOnce(&mut Video) -> Result<T, String>,
) -> Result<T, String> {
    let mut videos = store(window.app_handle()).videos.lock().map_err(error)?;
    let video = videos
        .get_mut(window.label())
        .ok_or("This recording is no longer available.")?;
    read(video)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoInfo {
    width: u32,
    height: u32,
    duration_ms: u64,
    /// The name of the file it was saved as, if it was.
    saved: Option<String>,
}
#[tauri::command]
pub async fn video_info(window: WebviewWindow) -> Result<VideoInfo, String> {
    with_video(&window, |video| {
        Ok(VideoInfo {
            width: video.clip.width,
            height: video.clip.height,
            duration_ms: milliseconds(video.clip.duration),
            saved: video.saved.as_deref().map(file_name),
        })
    })
}
#[tauri::command]
pub async fn video_bytes(window: WebviewWindow) -> Result<Response, String> {
    let mut source = with_video(&window, |video| video.clip.file.reopen().map_err(error))?;
    let mut bytes = Vec::new();
    source.read_to_end(&mut bytes).map_err(error)?;
    Ok(Response::new(bytes))
}
#[tauri::command]
pub async fn video_save(window: WebviewWindow) -> Result<Option<String>, String> {
    let mut dialog = window
        .dialog()
        .file()
        .set_file_name(settings::recording_name())
        .add_filter("Animated GIF", &["gif"]);
    let folder = settings::folder(window.app_handle());
    if folder.is_dir() {
        dialog = dialog.set_directory(folder);
    }
    let Some(path) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let path = path.into_path().map_err(error)?;
    let source = with_video(&window, |video| video.clip.file.reopen().map_err(error))?;
    write_copy(source, &path)?;
    with_video(&window, |video| {
        video.saved = Some(path.clone());
        Ok(())
    })?;
    Ok(Some(file_name(&path)))
}
/// Puts the GIF on the clipboard as a file, which chat apps and mail accept,
/// then closes the window and goes back to the app recorded from.
#[tauri::command]
pub async fn video_copy(window: WebviewWindow) -> Result<String, String> {
    let (saved, source, focus) = with_video(&window, |video| {
        Ok((
            video.saved.clone().filter(|path| path.is_file()),
            video.clip.file.reopen().map_err(error)?,
            video.focus,
        ))
    })?;
    let path = match saved {
        Some(path) => path,
        None => {
            // The clipboard keeps only the newest copy.
            let folder = window
                .app_handle()
                .path()
                .app_cache_dir()
                .map_err(error)?
                .join("Clipboard");
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).map_err(error)?;
            let path = folder.join(settings::recording_name());
            write_copy(source, &path)?;
            path
        }
    };
    arboard::Clipboard::new()
        .map_err(error)?
        .set()
        .file_list(&[&path])
        .map_err(error)?;
    window.close().map_err(error)?;
    if let Some(target) = focus {
        platform::restore(target);
    }
    Ok("Copied".into())
}
#[tauri::command]
pub async fn video_reveal(window: WebviewWindow) -> Result<(), String> {
    let path = with_video(&window, |video| {
        video
            .saved
            .clone()
            .ok_or_else(|| "Save the GIF first.".to_string())
    })?;
    if !path.is_file() {
        return Err(format!("{} is no longer there.", path.display()));
    }
    reveal(&path)
}
#[cfg(windows)]
fn reveal(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map_err(error)?;
    Ok(())
}
#[cfg(target_os = "macos")]
fn reveal(path: &Path) -> Result<(), String> {
    std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn()
        .map_err(error)?;
    Ok(())
}

pub fn shutdown(app: &AppHandle) {
    let recording = std::mem::take(&mut *state(app));
    if let Recording::Active(run) = recording {
        run.stop.store(true, Ordering::Release);
        if let Err(problem) = join(run.worker) {
            eprintln!("Could not finish recording during shutdown: {problem}");
        }
    }
    if let Ok(mut videos) = store(app).videos.lock() {
        videos.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{AnimationDecoder, codecs::gif::GifDecoder};
    use std::io::BufReader;

    fn region() -> Region {
        Region {
            x: 2,
            y: 3,
            width: 6,
            height: 4,
        }
    }
    fn source() -> RgbaImage {
        RgbaImage::from_fn(12, 10, |x, y| {
            image::Rgba([x as u8 * 20, y as u8 * 20, 120, 255])
        })
    }
    fn frames(file: &NamedTempFile) -> Vec<image::Frame> {
        GifDecoder::new(BufReader::new(file.reopen().unwrap()))
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap()
    }
    #[test]
    fn recording_crops_every_pixel_and_rejects_display_changes() {
        let image = source();
        let frame = xcap::Frame::new(12, 10, image.clone().into_raw());
        let out = prepare(frame, region(), (12, 10)).unwrap();
        assert_eq!(out.dimensions(), (6, 4));
        for (x, y, pixel) in out.enumerate_pixels() {
            assert_eq!(pixel, image.get_pixel(x + 2, y + 3));
        }
        assert!(
            prepare(
                xcap::Frame::new(12, 10, image.into_raw()),
                region(),
                (13, 10)
            )
            .is_err()
        );
    }
    #[test]
    fn immediate_stop_produces_a_playable_gif() {
        let (sender, receiver) = mpsc::sync_channel(1);
        drop(sender);
        let clip = encode(
            NamedTempFile::new().unwrap(),
            crop(&source(), region()).unwrap(),
            receiver,
            &AtomicBool::new(true),
            Instant::now(),
            region(),
            (12, 10),
        )
        .unwrap();
        let frames = frames(&clip.file);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].buffer().dimensions(), (6, 4));
        assert!(frames[0].delay().numer_denom_ms().0 >= 10);
    }
    #[test]
    fn recording_pipeline_preserves_frame_changes_and_elapsed_time() {
        let (sender, receiver) = mpsc::sync_channel(0);
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let started = Instant::now() - Duration::from_millis(300);
        let worker = thread::spawn(move || {
            encode(
                NamedTempFile::new().unwrap(),
                RgbaImage::from_pixel(6, 4, image::Rgba([255, 0, 0, 255])),
                receiver,
                &stopping,
                started,
                region(),
                (12, 10),
            )
        });
        for (color, ms) in [([0, 255, 0, 255], 100), ([0, 0, 255, 255], 200)] {
            sender
                .send(Captured {
                    frame: xcap::Frame::new(
                        12,
                        10,
                        RgbaImage::from_pixel(12, 10, image::Rgba(color)).into_raw(),
                    ),
                    at: Duration::from_millis(ms),
                })
                .unwrap();
        }
        stop.store(true, Ordering::Release);
        let clip = worker.join().unwrap().unwrap();
        let frames = frames(&clip.file);
        assert_eq!(frames.len(), 3);
        for (frame, color) in
            frames
                .iter()
                .zip([[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]])
        {
            assert_eq!(frame.buffer().dimensions(), (6, 4));
            assert_eq!(frame.buffer().get_pixel(0, 0).0, color);
        }
        assert_eq!(frames[0].delay().numer_denom_ms(), (100, 1));
        assert_eq!(frames[1].delay().numer_denom_ms(), (100, 1));
        assert!(frames[2].delay().numer_denom_ms().0 >= 100);
    }
    #[test]
    fn large_regions_are_scaled_without_changing_aspect_ratio() {
        let image = RgbaImage::new(1600, 800);
        let out = prepare(
            xcap::Frame::new(1600, 800, image.into_raw()),
            Region {
                x: 0,
                y: 0,
                width: 1600,
                height: 800,
            },
            (1600, 800),
        )
        .unwrap();
        assert_eq!(out.dimensions(), (1280, 640));
    }
    #[test]
    fn failed_capture_is_reported_and_removes_the_temporary_clip() {
        let (sender, receiver) = mpsc::sync_channel(1);
        sender
            .send(Captured {
                frame: xcap::Frame::new(13, 10, vec![0; 13 * 10 * 4]),
                at: Duration::from_millis(100),
            })
            .unwrap();
        let file = NamedTempFile::new().unwrap();
        let path = file.path().to_owned();
        let result = encode(
            file,
            crop(&source(), region()).unwrap(),
            receiver,
            &AtomicBool::new(false),
            Instant::now(),
            region(),
            (12, 10),
        );
        assert!(result.err().unwrap().contains("display changed size"));
        assert!(!path.exists());
    }

    // A 2x display at (100, 50), 1000 x 800 points, captured as 2000 x 1600 pixels.
    const DISPLAY: Bounds = Bounds {
        x: 100,
        y: 50,
        width: 1000,
        height: 800,
    };
    const IMAGE: (u32, u32) = (2000, 1600);
    const CONTROLS_SIZE: (f64, f64) = (220., 48.);
    fn area(x: u32, y: u32, width: u32, height: u32) -> Region {
        Region {
            x,
            y,
            width,
            height,
        }
    }
    #[test]
    fn controls_sit_centred_below_the_area_in_display_units() {
        // Pixels (400, 400)-(1200, 800) are points (200, 200)-(600, 400) on this display.
        let (x, y) = controls_position(DISPLAY, IMAGE, area(400, 400, 800, 400), CONTROLS_SIZE);
        assert_eq!((x, y), (100. + 400. - 110., 50. + 400. + GAP));
    }
    #[test]
    fn controls_go_above_an_area_at_the_bottom_and_inside_a_full_screen_one() {
        let (_, y) = controls_position(DISPLAY, IMAGE, area(0, 1000, 2000, 600), CONTROLS_SIZE);
        assert_eq!(y, 50. + 500. - GAP - 48.);
        let (x, y) = controls_position(DISPLAY, IMAGE, area(0, 0, 2000, 1600), CONTROLS_SIZE);
        assert_eq!((x, y), (100. + 500. - 110., 50. + 800. - GAP - 48.));
    }
    #[test]
    fn controls_stay_on_the_display_beside_an_area_at_its_edge() {
        let (x, _) = controls_position(DISPLAY, IMAGE, area(0, 400, 40, 40), CONTROLS_SIZE);
        assert_eq!(x, 100. + GAP);
        let (x, _) = controls_position(DISPLAY, IMAGE, area(1960, 400, 40, 40), CONTROLS_SIZE);
        assert_eq!(x, 100. + 1000. - 220. - GAP);
    }
}
