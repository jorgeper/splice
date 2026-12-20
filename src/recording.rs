use super::{Region, Session, Shot, crop, error, platform, settings};
use image::{
    Delay, Frame, RgbaImage,
    codecs::gif::{GifEncoder, Repeat},
};
use serde::Serialize;
use std::{
    io::{BufWriter, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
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
}
#[derive(Default)]
enum Recording {
    #[default]
    Idle,
    Starting,
    Active(Run),
    Finishing,
    Ready(Clip),
    Failed(String),
}
#[derive(Default)]
pub struct Store(Mutex<Recording>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    phase: &'static str,
    elapsed_ms: u64,
    width: u32,
    height: u32,
    problem: Option<String>,
}
fn milliseconds(duration: Duration) -> u64 {
    duration.as_millis().min(u64::MAX as u128) as u64
}
pub fn busy(app: &AppHandle) -> bool {
    !matches!(*app.state::<Store>().0.lock().unwrap(), Recording::Idle)
}
pub fn capturing(app: &AppHandle) -> bool {
    matches!(
        *app.state::<Store>().0.lock().unwrap(),
        Recording::Starting | Recording::Active(_) | Recording::Finishing
    )
}
fn join(worker: JoinHandle<Result<Clip, String>>) -> Result<Clip, String> {
    worker
        .join()
        .map_err(|_| "The recording worker stopped unexpectedly.".to_string())?
}
fn controls(app: &AppHandle) -> Result<WebviewWindow, String> {
    let window =
        WebviewWindowBuilder::new(app, "recording", WebviewUrl::App("recording.html".into()))
            .title("Splice - Recording")
            .inner_size(360., 116.)
            .resizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .visible(false)
            .build()
            .map_err(error)?;
    platform::exclude_recording(&window)?;
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            let mut state = handle.state::<Store>().inner().0.lock().unwrap();
            if matches!(
                *state,
                Recording::Starting | Recording::Active(_) | Recording::Finishing
            ) {
                api.prevent_close();
                super::alert(
                    &handle,
                    "Use Stop recording to finish your clip before closing.",
                );
            } else {
                *state = Recording::Idle;
            }
        }
    });
    Ok(window)
}
fn review_window(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("recording") {
        window.set_always_on_top(false).map_err(error)?;
        #[cfg(windows)]
        window.set_skip_taskbar(false).map_err(error)?;
        window
            .set_size(tauri::LogicalSize::new(720., 560.))
            .map_err(error)?;
        window.center().map_err(error)?;
        window.show().map_err(error)?;
        window.set_focus().map_err(error)?;
    }
    Ok(())
}
fn complete(app: &AppHandle, result: Result<Clip, String>) -> Result<(), String> {
    *app.state::<Store>().0.lock().map_err(error)? = match result {
        Ok(clip) => Recording::Ready(clip),
        Err(problem) => Recording::Failed(problem),
    };
    review_window(app)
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
    let focus = session
        .lock()
        .map_err(error)?
        .as_ref()
        .and_then(|shot| shot.focus);
    {
        let mut state = app.state::<Store>().inner().0.lock().map_err(error)?;
        if !matches!(*state, Recording::Idle) {
            return Err("Finish or discard the current recording first.".into());
        }
        *state = Recording::Starting;
    }
    let result = async {
        let shot = session
            .lock()
            .map_err(error)?
            .take()
            .ok_or("Capture expired")?;
        crop(&shot.image, region)?;
        window.hide().map_err(error)?;
        let recorder_window = controls(&app)?;
        recorder_window.show().map_err(error)?;
        if let Some(focus) = shot.focus {
            platform::restore(focus);
        }
        let folder = app.path().app_cache_dir().map_err(error)?;
        std::fs::create_dir_all(&folder).map_err(error)?;
        let file = NamedTempFile::new_in(folder).map_err(error)?;
        tauri::async_runtime::spawn_blocking(move || begin(shot, region, file))
            .await
            .map_err(error)?
    }
    .await;
    match result {
        Ok(run) => {
            *app.state::<Store>().0.lock().map_err(error)? = Recording::Active(run);
            Ok(())
        }
        Err(problem) => {
            *app.state::<Store>().0.lock().map_err(error)? = Recording::Idle;
            if let Some(controls) = app.get_webview_window("recording") {
                controls.close().map_err(error)?;
            }
            window.hide().map_err(error)?;
            if let Some(focus) = focus {
                platform::restore(focus);
            }
            Err(problem)
        }
    }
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
fn begin(shot: Shot, region: Region, file: NamedTempFile) -> Result<Run, String> {
    let dimensions = shot.image.dimensions();
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = stop.clone();
    let (ready_sender, ready) = mpsc::sync_channel::<Result<Instant, String>>(1);
    let worker = thread::spawn(move || {
        // Native capture objects (including macOS Objective-C objects) stay
        // on the thread that creates them; only RGBA frames cross threads.
        let source = (|| {
            let mut selected = None;
            for monitor in xcap::Monitor::all().map_err(error)? {
                if monitor.id().map_err(error)? == shot.monitor_id {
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

#[tauri::command]
pub fn recording_status(window: WebviewWindow) -> Result<Status, String> {
    if window.label() != "recording" {
        return Err("Recording controls are unavailable in this window.".into());
    }
    let app = window.app_handle();
    let mut state = app.state::<Store>().inner().0.lock().map_err(error)?;
    if matches!(&*state, Recording::Active(run) if run.worker.is_finished()) {
        let Recording::Active(run) = std::mem::take(&mut *state) else {
            unreachable!()
        };
        *state = match join(run.worker) {
            Ok(clip) => Recording::Ready(clip),
            Err(problem) => Recording::Failed(problem),
        };
        drop(state);
        review_window(app)?;
        state = app.state::<Store>().inner().0.lock().map_err(error)?;
    }
    let mut status = Status {
        phase: "idle",
        elapsed_ms: 0,
        width: 0,
        height: 0,
        problem: None,
    };
    match &*state {
        Recording::Idle => {}
        Recording::Starting => status.phase = "starting",
        Recording::Active(run) => {
            status.phase = "recording";
            status.elapsed_ms = milliseconds(run.started.elapsed());
        }
        Recording::Finishing => status.phase = "finishing",
        Recording::Ready(clip) => {
            status.phase = "ready";
            status.elapsed_ms = milliseconds(clip.duration);
            status.width = clip.width;
            status.height = clip.height;
        }
        Recording::Failed(problem) => {
            status.phase = "failed";
            status.problem = Some(problem.clone());
        }
    }
    Ok(status)
}
#[tauri::command]
pub async fn recording_stop(window: WebviewWindow) -> Result<(), String> {
    if window.label() != "recording" {
        return Err("Stop recording from its controls.".into());
    }
    let app = window.app_handle().clone();
    let run = {
        let mut state = app.state::<Store>().inner().0.lock().map_err(error)?;
        if !matches!(*state, Recording::Active(_)) {
            return Err("There is no active recording to stop.".into());
        }
        let Recording::Active(run) = std::mem::replace(&mut *state, Recording::Finishing) else {
            unreachable!()
        };
        run
    };
    run.stop.store(true, Ordering::Release);
    let result = tauri::async_runtime::spawn_blocking(move || join(run.worker))
        .await
        .map_err(error)?;
    complete(&app, result)
}
#[tauri::command]
pub fn recording_image(window: WebviewWindow) -> Result<Response, String> {
    let state = window.state::<Store>().inner().0.lock().map_err(error)?;
    if window.label() != "recording" {
        return Err("The clip is unavailable in this window.".into());
    }
    let Recording::Ready(clip) = &*state else {
        return Err("The clip is not ready yet.".into());
    };
    Ok(Response::new(
        std::fs::read(clip.file.path()).map_err(error)?,
    ))
}
#[tauri::command]
pub async fn recording_save(window: WebviewWindow) -> Result<Option<String>, String> {
    if window.label() != "recording" {
        return Err("Save the clip from its preview.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = window
            .dialog()
            .file()
            .set_file_name(format!(
                "Splice-{}.gif",
                chrono::Local::now().format("%Y-%m-%d-%H%M%S")
            ))
            .add_filter("Animated GIF", &["gif"]);
        let folder = settings::folder(window.app_handle());
        if folder.is_dir() {
            dialog = dialog.set_directory(folder);
        }
        let Some(path) = dialog.blocking_save_file() else {
            return Ok(None);
        };
        let path = path.into_path().map_err(error)?;
        let state = window.state::<Store>().inner().0.lock().map_err(error)?;
        let Recording::Ready(clip) = &*state else {
            return Err("The clip is no longer available.".into());
        };
        let mut source = clip.file.reopen().map_err(error)?;
        let parent = path.parent().ok_or("Choose a valid save folder.")?;
        let mut destination = NamedTempFile::new_in(parent).map_err(error)?;
        std::io::copy(&mut source, destination.as_file_mut()).map_err(error)?;
        destination.as_file().sync_all().map_err(error)?;
        destination.persist(&path).map_err(error)?;
        Ok(Some(
            path.file_name()
                .ok_or("Invalid file name")?
                .to_string_lossy()
                .into_owned(),
        ))
    })
    .await
    .map_err(error)?
}
#[tauri::command]
pub fn recording_discard(window: WebviewWindow) -> Result<(), String> {
    if window.label() != "recording" {
        return Err("Discard the clip from its preview.".into());
    }
    let mut state = window.state::<Store>().inner().0.lock().map_err(error)?;
    if matches!(
        *state,
        Recording::Starting | Recording::Active(_) | Recording::Finishing
    ) {
        return Err("Stop recording before discarding the clip.".into());
    }
    *state = Recording::Idle;
    drop(state);
    window.close().map_err(error)
}
pub fn shutdown(app: &AppHandle) {
    let mut state = app.state::<Store>().inner().0.lock().unwrap();
    let recording = std::mem::take(&mut *state);
    drop(state);
    if let Recording::Active(run) = recording {
        run.stop.store(true, Ordering::Release);
        if let Err(problem) = join(run.worker) {
            eprintln!("Could not finish recording during shutdown: {problem}");
        }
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
    fn gif_round_trips_multiple_frames_with_capture_timing() {
        let mut file = NamedTempFile::new().unwrap();
        let first = RgbaImage::from_pixel(6, 4, image::Rgba([255, 0, 0, 255]));
        let second = RgbaImage::from_pixel(6, 4, image::Rgba([0, 255, 0, 255]));
        {
            let mut encoder = GifEncoder::new_with_speed(file.as_file_mut(), 10);
            encoder.set_repeat(Repeat::Infinite).unwrap();
            write_frame(&mut encoder, first, Duration::from_millis(130)).unwrap();
            write_frame(&mut encoder, second, Duration::from_millis(270)).unwrap();
        }
        let frames = GifDecoder::new(BufReader::new(file.reopen().unwrap()))
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].buffer().dimensions(), (6, 4));
        assert_eq!(frames[0].buffer().get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(frames[1].buffer().get_pixel(0, 0).0, [0, 255, 0, 255]);
        assert_eq!(frames[0].delay().numer_denom_ms(), (130, 1));
        assert_eq!(frames[1].delay().numer_denom_ms(), (270, 1));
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
        let frames = GifDecoder::new(BufReader::new(clip.file.reopen().unwrap()))
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap();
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
        let frames = GifDecoder::new(BufReader::new(clip.file.reopen().unwrap()))
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap();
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
}
