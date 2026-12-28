//! Recording GIFs and editable video projects.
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
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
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

#[cfg(windows)]
mod desktop;
pub mod movie;
pub(crate) mod stats;

const FPS: u32 = 10;
pub(crate) const GIF_MAX_EDGE: u32 = 1280;
/// The window with the timer and Stop button.
const CONTROLS: &str = "recorder";
const ARRANGE: &str = "arrange";
const SOUND_TEST: &str = "sound-test";
/// Space between the selected area and the recording controls, in display units.
const GAP: f64 = 12.;

struct Clip {
    file: NamedTempFile,
    width: u32,
    height: u32,
    duration: Duration,
}
enum Take {
    Gif(Clip),
    Project(PathBuf),
}
enum Output {
    Gif(NamedTempFile),
    Project(movie::Capture),
}
struct Run {
    mic: Option<Arc<AtomicU8>>,
    level: Option<Arc<AtomicU8>>,
    monitor: Option<movie::Monitor>,
    stop: Arc<AtomicBool>,
    started: Instant,
    worker: JoinHandle<Result<Take, String>>,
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
    arrangement: Mutex<Option<tauri::async_runtime::Sender<ArrangeAction>>>,
    preview: AtomicU64,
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
fn join(worker: JoinHandle<Result<Take, String>>) -> Result<Take, String> {
    worker
        .join()
        .map_err(|_| "The recording stopped unexpectedly.".to_string())?
}

fn controls(app: &AppHandle, monitor: bool) -> Result<WebviewWindow, String> {
    let window = WebviewWindowBuilder::new(app, CONTROLS, WebviewUrl::App("recorder.html".into()))
        .title("Splice — Recording")
        .inner_size(288., if monitor { 226. } else { 64. })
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

#[tauri::command]
pub fn move_recorder(window: WebviewWindow) -> Result<(), String> {
    if !matches!(window.label(), CONTROLS | ARRANGE | SOUND_TEST) {
        return Err("Move the recording bar from its timer or webcam.".into());
    }
    window.start_dragging().map_err(error)
}

#[tauri::command]
pub fn recorder_frame(window: WebviewWindow) -> Result<Response, String> {
    if window.label() != CONTROLS {
        return Err("Webcam monitor is only available on the recording bar.".into());
    }
    let state = state(window.app_handle());
    let pixels = match &*state {
        Recording::Active(run) => run.monitor.as_ref().map(movie::Monitor::take).transpose()?,
        _ => None,
    };
    Ok(Response::new(pixels.unwrap_or_default()))
}

fn dismiss_guide(window: &WebviewWindow) {
    if let Err(e) = window
        .hide()
        .and_then(|_| window.set_ignore_cursor_events(false))
    {
        eprintln!("Could not dismiss the recording guide: {e}");
    }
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

#[derive(serde::Deserialize, Serialize)]
pub struct SoundSetup {
    selected: String,
    devices: Vec<(String, String)>,
}

#[derive(serde::Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ArrangeAction {
    Adjust,
    Cancel,
    Record,
    Sound(String),
}

#[tauri::command]
pub fn arrange_action(window: WebviewWindow, action: ArrangeAction) -> Result<(), String> {
    if !matches!(
        (window.label(), &action),
        (
            ARRANGE,
            ArrangeAction::Adjust | ArrangeAction::Cancel | ArrangeAction::Record
        ) | (SOUND_TEST, ArrangeAction::Sound(_) | ArrangeAction::Cancel)
    ) {
        return Err("Use the floating controls.".into());
    }
    if let Some(tx) = store(window.app_handle())
        .arrangement
        .lock()
        .map_err(error)?
        .as_ref()
    {
        let _ = tx.try_send(action);
    }
    Ok(())
}

// The display overlay must pass all clicks to the desktop while the user
// moves other apps. Only the separate, draggable controls intercept input.
#[tauri::command]
pub async fn arrange_windows(
    window: WebviewWindow,
    session: State<'_, Session>,
    region: Region,
    sound: Option<SoundSetup>,
) -> Result<ArrangeAction, String> {
    let app = window.app_handle();
    if window.label() != "capture" || capturing(app) {
        return Err("Choose a recording area first.".into());
    }
    let (bounds, image) = {
        let guard = session.lock().map_err(error)?;
        let shot = guard.as_ref().ok_or("Capture expired")?;
        (shot.bounds, shot.image.dimensions())
    };
    let testing = sound.is_some();
    let bar = if let Some(setup) = sound {
        let data = serde_json::to_string(&setup).map_err(error)?;
        WebviewWindowBuilder::new(app, SOUND_TEST, WebviewUrl::App("sound-test.html".into()))
            .title("Splice — Test computer audio")
            .initialization_script(format!("window.soundSetup = {data};"))
            .inner_size(464., 116.)
    } else {
        WebviewWindowBuilder::new(app, ARRANGE, WebviewUrl::App("arrange.html".into()))
            .title("Splice — Arrange windows")
            .inner_size(436., 52.)
    }
    .decorations(false)
    .resizable(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible(false)
    .build()
    .map_err(error)?;
    let (tx, mut rx) = tauri::async_runtime::channel(1);
    *store(app).arrangement.lock().map_err(error)? = Some(tx.clone());
    bar.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let _ = tx.try_send(ArrangeAction::Cancel);
        }
    });
    let result = async {
        place_controls(&bar, bounds, image, region)?;
        platform::exclude_recording(&bar)?;
        window.set_ignore_cursor_events(true).map_err(error)?;
        bar.show().map_err(error)?;
        #[cfg(target_os = "macos")]
        {
            // The selection overlay sits above normal floating windows.
            let top = bar.clone();
            bar.run_on_main_thread(move || {
                if let Ok(ptr) = top.ns_window() {
                    unsafe { &*ptr.cast::<objc2_app_kit::NSWindow>() }.setLevel(102);
                }
            })
            .map_err(error)?;
        }
        bar.set_focus().map_err(error)?;
        Ok::<_, String>(rx.recv().await.unwrap_or(ArrangeAction::Cancel))
    }
    .await;
    if testing {
        // Also release the audio stream if the bar closed via Alt+F4.
        movie::preview::movie_test_stop(app.clone());
    }
    let _ = bar.hide();
    let _ = bar.destroy();
    window.set_ignore_cursor_events(false).map_err(error)?;
    store(app).arrangement.lock().map_err(error)?.take();
    if matches!(result, Ok(ArrangeAction::Record | ArrangeAction::Adjust)) {
        // The original foreground window may no longer be in the frame.
        if let Some(shot) = session.lock().map_err(error)?.as_mut() {
            shot.focus = None;
        }
    }
    if !matches!(result, Ok(ArrangeAction::Record)) {
        let _ = window.set_focus();
    }
    result
}

#[tauri::command]
pub async fn recording_start(
    window: WebviewWindow,
    session: State<'_, Session>,
    region: Region,
    pointer: bool,
    movie: Option<movie::Options>,
    shade: bool,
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
    // The next recording starts with the same choice.
    if let Err(problem) = settings::show_pointer(&app, pointer) {
        eprintln!("Could not remember the pointer choice: {problem}");
    }
    let taken = session.lock().map_err(error).map(|mut shot| shot.take());
    let (focus, result) = match taken {
        Ok(Some(shot)) => {
            let focus = shot.focus;
            (
                focus,
                launch(&app, &window, shot, region, pointer, movie, shade).await,
            )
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
            if let Some(controls) = app.get_webview_window(CONTROLS) {
                let _ = controls.destroy();
            }
            dismiss_guide(&window);
            *state(&app) = Recording::Idle;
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
    show_pointer: bool,
    movie: Option<movie::Options>,
    shade: bool,
) -> Result<Run, String> {
    crop(&shot.image, region)?;
    let source = Source {
        region,
        dimensions: shot.image.dimensions(),
        origin: (shot.bounds.x, shot.bounds.y),
    };
    if shade
        && (region.width, region.height) != source.dimensions
        && movie.as_ref().is_none_or(|m| m.window.is_none())
    {
        platform::exclude_recording(window)?;
        window.set_ignore_cursor_events(true).map_err(error)?;
    } else {
        window.hide().map_err(error)?;
    }
    let output = if let Some(options) = movie {
        let mut capture = movie::Capture::new(settings::folder(app), options)?;
        capture.scale = (
            source.dimensions.0 as f64 / shot.bounds.width as f64,
            source.dimensions.1 as f64 / shot.bounds.height as f64,
        );
        Output::Project(capture)
    } else {
        let folder = app.path().app_cache_dir().map_err(error)?;
        std::fs::create_dir_all(&folder).map_err(error)?;
        Output::Gif(NamedTempFile::new_in(folder).map_err(error)?)
    };
    let controls = controls(
        app,
        matches!(&output, Output::Project(c) if c.monitor.is_some()),
    )?;
    place_controls(&controls, shot.bounds, source.dimensions, region)?;
    controls.show().map_err(error)?;
    if let Some(focus) = shot.focus {
        platform::restore(focus);
    }
    let (monitor, focus) = (shot.monitor_id, shot.focus);
    drop(shot);
    tauri::async_runtime::spawn_blocking(move || {
        begin(monitor, source, show_pointer, focus, output)
    })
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
    if let Some(window) = app.get_webview_window("capture") {
        dismiss_guide(&window);
    }
    let app = app.clone();
    thread::spawn(move || {
        let Run { worker, focus, .. } = run;
        let result = join(worker);
        super::set_record_item(&app, false);
        if let Some(controls) = app.get_webview_window(CONTROLS) {
            let _ = controls.destroy();
        }
        *state(&app) = Recording::Idle;
        if let Err(problem) = result.and_then(|take| match take {
            Take::Gif(clip) => open(&app, clip, focus),
            Take::Project(path) => super::project::open(&app, path),
        }) {
            super::alert(&app, problem);
        }
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    phase: &'static str,
    elapsed_ms: u64,
    mic_level: Option<u8>,
    system_level: Option<u8>,
    monitor: bool,
}
#[tauri::command]
pub async fn recording_status(app: AppHandle) -> Result<Status, String> {
    let (status, failed, monitor, mic_level, system_level) = {
        let state = state(&app);
        let status = match &*state {
            Recording::Idle => ("idle", 0),
            Recording::Starting => ("starting", 0),
            Recording::Active(run) => ("recording", milliseconds(run.started.elapsed())),
            Recording::Finishing => ("finishing", 0),
        };
        let failed = matches!(&*state, Recording::Active(run) if run.worker.is_finished());
        (
            status,
            failed,
            matches!(&*state, Recording::Active(run) if run.monitor.is_some()),
            match &*state {
                Recording::Active(run) => run
                    .mic
                    .as_ref()
                    .map(|level| level.swap(0, Ordering::Relaxed)),
                _ => None,
            },
            match &*state {
                Recording::Active(run) => run
                    .level
                    .as_ref()
                    .map(|level| level.swap(0, Ordering::Relaxed)),
                _ => None,
            },
        )
    };
    // The recorder gave up by itself, say because the display went away.
    if failed {
        stop(&app);
    }
    Ok(Status {
        mic_level,
        system_level,
        monitor,
        phase: status.0,
        elapsed_ms: status.1,
    })
}
#[tauri::command]
pub async fn recording_stop(app: AppHandle) -> Result<(), String> {
    stop(&app);
    Ok(())
}

/// Checks a frame against the display it came from and keeps the chosen area.
fn cut(frame: xcap::Frame, source: Source) -> Result<RgbaImage, String> {
    if (frame.width, frame.height) != source.dimensions {
        return Err(
            "The display changed size during recording. Please select the area again.".into(),
        );
    }
    let image = RgbaImage::from_raw(frame.width, frame.height, frame.raw)
        .ok_or("Invalid recording frame")?;
    if source.region.x == 0
        && source.region.y == 0
        && (source.region.width, source.region.height) == source.dimensions
    {
        return Ok(image);
    }
    crop(&image, source.region)
}
/// A frame as it goes into the GIF: the area, the pointer drawn on it, and
/// no larger than `GIF_MAX_EDGE`.
fn compose(area: &RgbaImage, source: Source, pointer: Option<&Pointer>) -> RgbaImage {
    let mut image = area.clone();
    draw_pointer(&mut image, source, pointer);
    if image.width().max(image.height()) > GIF_MAX_EDGE {
        image::DynamicImage::ImageRgba8(image)
            .resize(
                GIF_MAX_EDGE,
                GIF_MAX_EDGE,
                image::imageops::FilterType::Triangle,
            )
            .into_rgba8()
    } else {
        image
    }
}
fn draw_pointer(image: &mut RgbaImage, source: Source, pointer: Option<&Pointer>) {
    if let Some(pointer) = pointer {
        let (region, origin) = (source.region, source.origin);
        image::imageops::overlay(
            image,
            pointer.image.as_ref(),
            i64::from(pointer.x) - i64::from(origin.0) - i64::from(region.x),
            i64::from(pointer.y) - i64::from(origin.1) - i64::from(region.y),
        );
    }
}
/// A frame with the moment the display showed it. Only Windows says when;
/// elsewhere it is the moment the frame arrived.
#[cfg(windows)]
fn timed(frame: desktop::Timed) -> (Instant, xcap::Frame) {
    frame
}
#[cfg(not(windows))]
fn timed(frame: xcap::Frame) -> (Instant, xcap::Frame) {
    (Instant::now(), frame)
}
/// Gives the memory of a frame that is done with back to the recorder.
pub(crate) fn recycle(image: RgbaImage) {
    #[cfg(windows)]
    desktop::recycle(image.into_raw());
    #[cfg(not(windows))]
    drop(image);
}
/// A pointer that a test moves, in place of the one the person holds.
#[cfg(test)]
pub(crate) type TestPointer = Box<dyn Fn() -> Option<Pointer> + Send>;
#[cfg(test)]
pub(crate) static TEST_POINTER: Mutex<Option<TestPointer>> = Mutex::new(None);
fn sample(pointers: &mut platform::PointerSampler) -> Option<Pointer> {
    #[cfg(test)]
    if let Some(pointer) = &*TEST_POINTER.lock().unwrap_or_else(|e| e.into_inner()) {
        return pointer();
    }
    pointers.sample()
}
/// A new frame of the screen, or only the pointer having moved over the old one.
struct Captured {
    frame: Option<xcap::Frame>,
    /// When the display showed it, since the recording started.
    at: Duration,
    pointer: Option<Pointer>,
}
/// The pointer as it looked when a frame arrived: its picture, and where its
/// top-left corner was in screen coordinates.
#[derive(Clone)]
pub struct Pointer {
    pub image: Arc<RgbaImage>,
    pub x: i32,
    pub y: i32,
}
impl Pointer {
    fn key(&self) -> (i32, i32, usize) {
        (self.x, self.y, Arc::as_ptr(&self.image) as usize)
    }
}
/// Rebuilds a cursor's transparency from two drawings of it, one on black and
/// one on white, both BGRA. Pixels that invert what is under them (the text
/// cursor's) come out black, which reads on the light pages most apps show.
/// Only Windows needs it: on a Mac the recorder draws the pointer.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn pointer_from_backgrounds(
    width: u32,
    height: u32,
    on_black: &[u8],
    on_white: &[u8],
) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        let i = ((y * width + x) * 4) as usize;
        let (black, white) = (&on_black[i..i + 3], &on_white[i..i + 3]);
        if white.iter().zip(black).any(|(w, b)| w < b) {
            return image::Rgba([0, 0, 0, 255]);
        }
        let spread = white
            .iter()
            .zip(black)
            .map(|(w, b)| u32::from(w - b))
            .max()
            .unwrap_or(0);
        let alpha = 255 - spread.min(255);
        if alpha == 0 {
            return image::Rgba([0, 0, 0, 0]);
        }
        let straight = |channel: u8| (u32::from(channel) * 255 / alpha).min(255) as u8;
        image::Rgba([
            straight(black[2]),
            straight(black[1]),
            straight(black[0]),
            alpha as u8,
        ])
    })
}
/// What a frame needs besides its pixels: the area kept, the display's size
/// and where it sits, which a pointer's place is measured from.
#[derive(Clone, Copy)]
struct Source {
    region: Region,
    dimensions: (u32, u32),
    origin: (i32, i32),
}
fn begin(
    monitor_id: u32,
    source: Source,
    show_pointer: bool,
    focus: Option<platform::Focus>,
    output: Output,
) -> Result<Run, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let (ready_sender, ready) = mpsc::sync_channel::<Result<Instant, String>>(1);
    // Where the recorder cannot draw the pointer, Splice draws it on each frame.
    let draw_pointer = show_pointer && !platform::RECORDER_DRAWS_POINTER;
    let (monitor, level, mic) = match &output {
        Output::Project(capture) => (
            capture.monitor.clone(),
            capture.level.clone(),
            capture.mic.clone(),
        ),
        Output::Gif(_) => (None, None, None),
    };
    let worker = thread::spawn(move || {
        if let Output::Project(capture) = &output
            && let Some(id) = capture.options.window
        {
            return capture.window(id, &stopping, ready_sender);
        }
        let fps = match &output {
            Output::Gif(_) => FPS,
            Output::Project(capture) => capture.options.fps,
        };
        let mut pointers = platform::PointerSampler::default();
        // Native capture objects (including macOS Objective-C objects) stay
        // on the thread that creates them; only RGBA frames cross threads.
        let opened = (|| {
            let mut selected = None;
            for monitor in xcap::Monitor::all().map_err(error)? {
                if monitor.id().map_err(error)? == monitor_id {
                    selected = Some(monitor);
                    break;
                }
            }
            let monitor = selected.ok_or("The selected display is no longer available.")?;
            // A video takes the display's own byte order; a GIF needs RGBA.
            #[cfg(windows)]
            let (recorder, frames, source) = desktop::start(
                monitor.id().map_err(error)?,
                source,
                fps,
                match &output {
                    Output::Gif(_) => desktop::Order::Rgba,
                    Output::Project(_) => desktop::Order::Bgra,
                },
            )?;
            #[cfg(not(windows))]
            let (recorder, frames, source) = {
                let options = xcap::VideoRecorderOptions::default()
                    .fps(fps)
                    .captures_cursor(show_pointer && platform::RECORDER_DRAWS_POINTER)
                    .excludes_own_windows(true);
                let (recorder, frames) = monitor
                    .video_recorder_with_options(options)
                    .map_err(error)?;
                recorder.start().map_err(error)?;
                (recorder, frames, source)
            };
            let first = frames
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| {
                    "No recording frame arrived. Check screen capture permissions and try again."
                        .to_string()
                })
                .and_then(|frame| {
                    let pointer = draw_pointer.then(|| sample(&mut pointers)).flatten();
                    Ok((cut(timed(frame).1, source)?, pointer))
                });
            let first = match first {
                Ok(first) => first,
                Err(problem) => {
                    drop(frames);
                    recorder.stop().map_err(error)?;
                    return Err(problem);
                }
            };
            Ok::<_, String>((recorder, frames, first, source))
        })();
        let (recorder, frames, (first, first_pointer), source) = match opened {
            Ok(source) => source,
            Err(problem) => {
                let _ = ready_sender.send(Err(problem.clone()));
                return Err(problem);
            }
        };
        let first_pointer_key = first_pointer.as_ref().map(Pointer::key);
        let started = Instant::now();
        if ready_sender.send(Ok(started)).is_err() {
            drop(frames);
            recorder.stop().map_err(error)?;
            return Err("Recording was canceled before it could start.".into());
        }
        let (sender, receiver) = mpsc::sync_channel(2);
        let reading = stopping.clone();
        // Keep capture independent of compression, with only a few full-size
        // frames queued for the encoder.
        let reader = thread::spawn(move || {
            // A frame the encoder had no room for yet; a newer one replaces it.
            let mut waiting: Option<(Instant, xcap::Frame)> = None;
            let mut drawn = first_pointer_key;
            // While the screen is still, look at the pointer once a frame, on
            // a steady beat: looking a little late each time would show it
            // standing still in one frame of every few.
            let interval = Duration::from_secs_f64(1. / f64::from(fps));
            let mut look = Instant::now() + interval;
            while !reading.load(Ordering::Acquire) {
                // Every frame that arrives was chosen for the frame rate, so
                // each goes on in its turn, with the time the display showed it.
                match frames.recv_timeout(look.saturating_duration_since(Instant::now())) {
                    Ok(frame) => {
                        if waiting.replace(timed(frame)).is_some() {
                            stats::STATS.discarded.add();
                        }
                        look = Instant::now() + interval;
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        look += interval;
                        if look < Instant::now() {
                            look = Instant::now() + interval;
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                // The screen sends no frame when only the pointer moves, so
                // its moves are sent on their own.
                let pointer = draw_pointer.then(|| sample(&mut pointers)).flatten();
                let key = pointer.as_ref().map(Pointer::key);
                if waiting.is_none() && key == drawn {
                    continue;
                }
                let (shown, frame) = waiting.take().unzip();
                match sender.try_send(Captured {
                    frame,
                    at: shown
                        .unwrap_or_else(Instant::now)
                        .saturating_duration_since(started),
                    pointer,
                }) {
                    Ok(()) => drawn = key,
                    Err(TrySendError::Full(captured)) => {
                        waiting = captured.frame.map(|frame| (started + captured.at, frame));
                    }
                    Err(TrySendError::Disconnected(_)) => break,
                }
            }
        });
        let result = match output {
            Output::Gif(file) => encode(
                file,
                (first, first_pointer),
                receiver,
                &stopping,
                started,
                source,
            )
            .map(Take::Gif),
            Output::Project(capture) => {
                capture.screen(first, first_pointer, receiver, &stopping, source, started)
            }
        };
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
        mic,
        level,
        monitor,
        stop,
        started,
        worker,
        focus,
    })
}
fn encode(
    mut file: NamedTempFile,
    first: (RgbaImage, Option<Pointer>),
    frames: Receiver<Captured>,
    stop: &AtomicBool,
    started: Instant,
    source: Source,
) -> Result<Clip, String> {
    let (mut area, mut pointer) = first;
    let mut pending = compose(&area, source, pointer.as_ref());
    let (width, height) = pending.dimensions();
    let mut writer = BufWriter::new(file.as_file_mut());
    let mut encoder = GifEncoder::new_with_speed(&mut writer, 10);
    encoder.set_repeat(Repeat::Infinite).map_err(error)?;
    let mut pending_at = Duration::ZERO;
    while !stop.load(Ordering::Acquire) {
        match frames.recv_timeout(Duration::from_millis(100)) {
            Ok(captured) => {
                if let Some(frame) = captured.frame {
                    area = cut(frame, source)?;
                }
                pointer = captured.pointer;
                let next = compose(&area, source, pointer.as_ref());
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
/// A path as Explorer reads it. The long form (`\\?\C:\…`), which asking
/// the system where a file really is gives, makes it open Documents instead.
#[cfg(windows)]
fn plain(path: &Path) -> String {
    let text = path.display().to_string();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    }
}
#[cfg(windows)]
pub(crate) fn reveal(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", plain(path)))
        .spawn()
        .map_err(error)?;
    Ok(())
}
#[cfg(target_os = "macos")]
pub(crate) fn reveal(path: &Path) -> Result<(), String> {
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

    #[test]
    #[cfg(windows)]
    fn a_file_is_shown_to_explorer_by_its_plain_path() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("project.splice");
        std::fs::write(&file, b"").unwrap();
        // A video project keeps where its file really is, in the long form.
        let real = file.canonicalize().unwrap();
        assert!(real.display().to_string().starts_with(r"\\?\"));
        let shown = plain(&real);
        assert!(!shown.starts_with(r"\\?"));
        assert_eq!(Path::new(&shown).canonicalize().unwrap(), real);
        assert_eq!(
            plain(Path::new(r"\\?\UNC\nas\video\a.mp4")),
            r"\\nas\video\a.mp4"
        );
        assert_eq!(plain(Path::new(r"C:\Videos\a.mp4")), r"C:\Videos\a.mp4");
    }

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
    fn display() -> Source {
        Source {
            region: region(),
            dimensions: (12, 10),
            origin: (100, 50),
        }
    }
    fn frame(color: [u8; 4]) -> xcap::Frame {
        xcap::Frame::new(
            12,
            10,
            RgbaImage::from_pixel(12, 10, image::Rgba(color)).into_raw(),
        )
    }
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const RED: [u8; 4] = [255, 0, 0, 255];
    /// A 2 x 2 red pointer whose corner is at area pixel (x, y) of `display()`.
    fn pointer_at(x: i32, y: i32) -> Pointer {
        Pointer {
            image: Arc::new(RgbaImage::from_pixel(2, 2, image::Rgba(RED))),
            x: 100 + 2 + x,
            y: 50 + 3 + y,
        }
    }
    fn encode_all(
        first: (RgbaImage, Option<Pointer>),
        sent: Vec<Captured>,
        started: Instant,
    ) -> Result<Clip, String> {
        let (sender, receiver) = mpsc::sync_channel(0);
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let worker = thread::spawn(move || {
            encode(
                NamedTempFile::new().unwrap(),
                first,
                receiver,
                &stopping,
                started,
                display(),
            )
        });
        for captured in sent {
            sender.send(captured).unwrap();
        }
        stop.store(true, Ordering::Release);
        drop(sender);
        worker.join().unwrap()
    }
    #[test]
    fn recording_crops_every_pixel_and_rejects_display_changes() {
        let image = source();
        let out = cut(
            xcap::Frame::new(12, 10, image.clone().into_raw()),
            display(),
        )
        .unwrap();
        assert_eq!(out.dimensions(), (6, 4));
        for (x, y, pixel) in out.enumerate_pixels() {
            assert_eq!(pixel, image.get_pixel(x + 2, y + 3));
        }
        let changed = Source {
            dimensions: (13, 10),
            ..display()
        };
        assert!(cut(xcap::Frame::new(12, 10, image.into_raw()), changed).is_err());
    }
    #[test]
    fn the_pointer_is_drawn_where_it_was_on_screen() {
        let area = RgbaImage::from_pixel(6, 4, image::Rgba(BLACK));
        let out = compose(&area, display(), Some(&pointer_at(2, 1)));
        for (x, y, pixel) in out.enumerate_pixels() {
            let inside = (2..4).contains(&x) && (1..3).contains(&y);
            assert_eq!(pixel.0, if inside { RED } else { BLACK }, "at {x},{y}");
        }
        // Partly outside the area, only the part inside is drawn.
        let out = compose(&area, display(), Some(&pointer_at(-1, 3)));
        assert_eq!(out.get_pixel(0, 3).0, RED);
        assert_eq!(out.get_pixel(1, 3).0, BLACK);
        assert_eq!(out.get_pixel(0, 2).0, BLACK);
    }
    #[test]
    fn a_cursor_drawn_on_black_and_white_keeps_its_transparency() {
        // BGRA pixels: opaque blue, clear, half-see-through grey, and inverting.
        let on_black = [255, 0, 0, 0, 0, 0, 0, 0, 64, 64, 64, 0, 255, 255, 255, 0];
        let on_white = [255, 0, 0, 0, 255, 255, 255, 0, 192, 192, 192, 0, 0, 0, 0, 0];
        let image = pointer_from_backgrounds(4, 1, &on_black, &on_white);
        assert_eq!(image.get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(image.get_pixel(1, 0).0[3], 0);
        assert_eq!(image.get_pixel(2, 0).0, [128, 128, 128, 127]);
        assert_eq!(image.get_pixel(3, 0).0, BLACK);
    }
    #[test]
    fn immediate_stop_produces_a_playable_gif() {
        let (sender, receiver) = mpsc::sync_channel(1);
        drop(sender);
        let clip = encode(
            NamedTempFile::new().unwrap(),
            (crop(&source(), region()).unwrap(), None),
            receiver,
            &AtomicBool::new(true),
            Instant::now(),
            display(),
        )
        .unwrap();
        let frames = frames(&clip.file);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].buffer().dimensions(), (6, 4));
        assert!(frames[0].delay().numer_denom_ms().0 >= 10);
    }
    #[test]
    fn recording_pipeline_preserves_frame_changes_and_elapsed_time() {
        let sent = [([0, 255, 0, 255], 100), ([0, 0, 255, 255], 200)]
            .map(|(color, ms)| Captured {
                frame: Some(frame(color)),
                at: Duration::from_millis(ms),
                pointer: None,
            })
            .into();
        let first = RgbaImage::from_pixel(6, 4, image::Rgba(RED));
        let started = Instant::now() - Duration::from_millis(300);
        let clip = encode_all((first, None), sent, started).unwrap();
        let frames = frames(&clip.file);
        assert_eq!(frames.len(), 3);
        for (frame, color) in frames.iter().zip([RED, [0, 255, 0, 255], [0, 0, 255, 255]]) {
            assert_eq!(frame.buffer().dimensions(), (6, 4));
            assert_eq!(frame.buffer().get_pixel(0, 0).0, color);
        }
        assert_eq!(frames[0].delay().numer_denom_ms(), (100, 1));
        assert_eq!(frames[1].delay().numer_denom_ms(), (100, 1));
        assert!(frames[2].delay().numer_denom_ms().0 >= 100);
    }
    #[test]
    fn the_pointer_moves_over_a_screen_that_does_not_change() {
        let sent = vec![
            Captured {
                frame: None,
                at: Duration::from_millis(100),
                pointer: Some(pointer_at(4, 2)),
            },
            Captured {
                frame: None,
                at: Duration::from_millis(200),
                pointer: None,
            },
        ];
        let first = RgbaImage::from_pixel(6, 4, image::Rgba(BLACK));
        let clip = encode_all((first, Some(pointer_at(0, 0))), sent, Instant::now()).unwrap();
        let frames = frames(&clip.file);
        assert_eq!(frames.len(), 3);
        let red_at = |frame: &image::Frame, x, y| frame.buffer().get_pixel(x, y).0 == RED;
        assert!(red_at(&frames[0], 0, 0) && !red_at(&frames[0], 4, 2));
        assert!(!red_at(&frames[1], 0, 0) && red_at(&frames[1], 4, 2));
        // The pointer left the screen: the same screen with no pointer.
        assert!(frames[2].buffer().pixels().all(|pixel| pixel.0 == BLACK));
    }
    #[test]
    fn large_regions_are_scaled_without_changing_aspect_ratio() {
        let source = Source {
            region: Region {
                x: 0,
                y: 0,
                width: 1600,
                height: 800,
            },
            dimensions: (1600, 800),
            origin: (0, 0),
        };
        let area = cut(xcap::Frame::new(1600, 800, vec![0; 1600 * 800 * 4]), source).unwrap();
        assert_eq!(compose(&area, source, None).dimensions(), (1280, 640));
    }
    #[test]
    fn failed_capture_is_reported_and_removes_the_temporary_clip() {
        let (sender, receiver) = mpsc::sync_channel(1);
        sender
            .send(Captured {
                frame: Some(xcap::Frame::new(13, 10, vec![0; 13 * 10 * 4])),
                at: Duration::from_millis(100),
                pointer: None,
            })
            .unwrap();
        let file = NamedTempFile::new().unwrap();
        let path = file.path().to_owned();
        let result = encode(
            file,
            (crop(&source(), region()).unwrap(), None),
            receiver,
            &AtomicBool::new(false),
            Instant::now(),
            display(),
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
