use super::{Captured, Pointer, Source, Take, cut, stats::STATS};
use crate::{
    error,
    project::{self, AUDIO, CAMERA, Project, SCREEN, ffmpeg, unavailable},
};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
        mpsc::{Receiver, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub mod preview;
mod system;

#[derive(Deserialize)]
pub struct Options {
    pub(super) window: Option<u32>,
    pub(super) fps: u32,
    camera: Option<String>,
    audio: Option<String>,
    #[serde(default)]
    monitor: bool,
    #[serde(default)]
    tracking: bool,
    system: Option<String>,
}

// The encoder never waits for the UI: the monitor takes only the latest frame.
#[derive(Clone, Default)]
pub(super) struct Monitor(Arc<Mutex<Vec<u8>>>);

impl Monitor {
    pub(super) fn take(&self) -> Result<Vec<u8>, String> {
        Ok(std::mem::take(&mut *self.0.lock().map_err(error)?))
    }

    fn read(&self, mut output: impl Read) -> std::io::Result<()> {
        loop {
            let mut pixels = vec![0; 320 * 180 * 4];
            match output.read_exact(&mut pixels) {
                Ok(()) => *self.0.lock().unwrap_or_else(|e| e.into_inner()) = pixels,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }
}

#[derive(Default, Serialize)]
pub struct Inputs {
    windows: Vec<(u32, String)>,
    camera: Vec<(String, String)>,
    audio: Vec<(String, String)>,
    system: Vec<(String, String)>,
    system_error: Option<String>,
}

#[cfg(windows)]
fn devices(list: &str, inputs: &mut Inputs) {
    let mut lines = list.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((_, device)) = line.split_once('"') else {
            continue;
        };
        let Some((name, kind)) = device.rsplit_once('"') else {
            continue;
        };
        let items = match kind.trim() {
            "(video)" => &mut inputs.camera,
            "(audio)" => &mut inputs.audio,
            _ => continue,
        };
        // DirectShow interprets ':' in a friendly name as a second input.
        // Its alternative name also distinguishes devices with identical labels.
        let id = lines
            .peek()
            .and_then(|line| line.split_once("Alternative name \""))
            .and_then(|(_, rest)| rest.split_once('"'))
            .map(|(alias, _)| alias)
            .filter(|alias| !alias.is_empty())
            .unwrap_or(name);
        items.push((id.to_string(), name.to_string()));
    }
}

#[cfg(target_os = "macos")]
fn devices(list: &str, inputs: &mut Inputs) {
    let mut audio = false;
    for line in list.lines() {
        if line.contains("AVFoundation audio devices:") {
            audio = true;
        }
        let Some((_, device)) = line.split_once("] [") else {
            continue;
        };
        let Some((id, name)) = device.split_once("] ") else {
            continue;
        };
        if id.parse::<u32>().is_err() || name.starts_with("Capture screen ") {
            continue;
        }
        let items = if audio {
            &mut inputs.audio
        } else {
            &mut inputs.camera
        };
        items.push((id.to_string(), name.to_string()));
    }
}

#[tauri::command]
pub async fn movie_inputs() -> Result<Inputs, String> {
    tauri::async_runtime::spawn_blocking(|| {
        // Both backends print their list to stderr and exit without opening a stream.
        #[cfg(windows)]
        let args = ["-list_devices", "true", "-f", "dshow", "-i", "dummy"];
        #[cfg(target_os = "macos")]
        let args = ["-f", "avfoundation", "-list_devices", "true", "-i", ":"];
        let output = ffmpeg().args(args).output().map_err(unavailable)?;
        let list = String::from_utf8_lossy(&output.stderr);
        if list.contains("Unknown input format") {
            return Err(format!("FFmpeg has no capture backend: {list}"));
        }
        let mut inputs = Inputs::default();
        devices(&list, &mut inputs);
        match system::devices() {
            Ok(devices) => inputs.system = devices,
            Err(e) => inputs.system_error = Some(e),
        }
        for window in xcap::Window::all().map_err(error)? {
            if window.pid().ok() == Some(std::process::id())
                || window.is_minimized().unwrap_or(true)
            {
                continue;
            }
            if let (Ok(id), Ok(title)) = (window.id(), window.title())
                && !title.trim().is_empty()
            {
                inputs.windows.push((id, title));
            }
        }
        Ok(inputs)
    })
    .await
    .map_err(error)?
}

pub(super) struct Capture {
    folder: PathBuf,
    pub(super) options: Options,
    pub(super) scale: (f64, f64),
    pub(super) monitor: Option<Monitor>,
    pub(super) mic: Option<Arc<AtomicU8>>,
    pub(super) level: Option<Arc<AtomicU8>>,
}

impl Capture {
    pub(super) fn new(root: PathBuf, options: Options) -> Result<Self, String> {
        if !project::supported_fps(options.fps) {
            return Err("Choose a supported frame rate.".into());
        }
        fs::create_dir_all(&root).map_err(error)?;
        let name = jiff::ZonedDateTime::now()
            .strftime("Video %Y-%m-%d at %H.%M.%S")
            .to_string();
        let folder = crate::settings::unused_path(&root, &name);
        fs::create_dir(&folder).map_err(error)?;
        let monitor = (options.monitor && options.camera.is_some()).then(Monitor::default);
        Ok(Self {
            folder,
            scale: (1., 1.),
            mic: options.audio.as_ref().map(|_| Arc::default()),
            level: options.system.as_ref().map(|_| Arc::default()),
            options,
            monitor,
        })
    }

    pub(super) fn screen(
        &self,
        first: RgbaImage,
        pointer: Option<Pointer>,
        frames: Receiver<Captured>,
        stop: &AtomicBool,
        source: Source,
        started: Instant,
    ) -> Result<Take, String> {
        // On Windows the frames come as the display has them, blue first.
        let bgra = cfg!(windows);
        let mut brush = Brush::new(bgra);
        let mut image = first;
        brush.paint(&mut image, source, pointer.as_ref());
        self.record(
            image,
            if bgra { "bgra" } else { "rgba" },
            stop,
            || {
                let (x, y) = crate::platform::pointer().ok()?;
                Some((
                    ((x - source.origin.0) as f64 * self.scale.0) as i32 - source.region.x as i32,
                    ((y - source.origin.1) as f64 * self.scale.1) as i32 - source.region.y as i32,
                ))
            },
            |until| {
                let captured =
                    match frames.recv_timeout(until.saturating_duration_since(Instant::now())) {
                        Ok(c) => c,
                        Err(RecvTimeoutError::Timeout) => return Ok(None),
                        Err(RecvTimeoutError::Disconnected) if stop.load(Ordering::Acquire) => {
                            return Ok(None);
                        }
                        Err(_) => return Err("The display stopped sending frames.".into()),
                    };
                let kind = match captured.frame {
                    Some(_) => Kind::Picture,
                    None => Kind::Pointer,
                };
                Ok(Some((started + captured.at, kind, captured)))
            },
            // The picture is changed where it is: a copy of a large display
            // for every frame costs more than the frame's whole budget allows.
            |captured, image| {
                let preparing = Instant::now();
                match captured.frame {
                    Some(frame) => {
                        STATS.received.add();
                        brush.forget();
                        super::recycle(std::mem::replace(image, cut(frame, source)?));
                    }
                    None => brush.lift(image),
                }
                brush.paint(image, source, captured.pointer.as_ref());
                STATS.prepare.since(preparing);
                Ok(())
            },
        )
    }

    pub(super) fn window(
        &self,
        id: u32,
        stop: &AtomicBool,
        ready: SyncSender<Result<Instant, String>>,
    ) -> Result<Take, String> {
        let window = xcap::Window::all()
            .map_err(error)?
            .into_iter()
            .find(|w| w.id().ok() == Some(id))
            .ok_or("The selected window closed.")?;
        let first = window.capture_image().map_err(error)?;
        ready.send(Ok(Instant::now())).map_err(error)?;
        let scale = (
            first.width() as f64 / window.width().map_err(error)?.max(1) as f64,
            first.height() as f64 / window.height().map_err(error)?.max(1) as f64,
        );
        let interval = Duration::from_secs_f64(1. / f64::from(self.options.fps));
        let mut due = Instant::now() + interval;
        let size = first.dimensions();
        self.record(
            first,
            "rgba",
            stop,
            || {
                let (x, y) = crate::platform::pointer().ok()?;
                Some((
                    ((x - window.x().ok()?) as f64 * scale.0) as i32,
                    ((y - window.y().ok()?) as f64 * scale.1) as i32,
                ))
            },
            |_| {
                if window.is_minimized().map_err(error)? {
                    return Err("The recorded window was minimized.".into());
                }
                // One picture for each frame, and no faster.
                let now = Instant::now();
                thread::sleep(due.saturating_duration_since(now));
                due = (due + interval).max(now);
                let at = Instant::now();
                let image = window.capture_image().map_err(error)?;
                Ok(Some((at, Kind::Picture, image)))
            },
            |frame, image| {
                if frame.dimensions() != size {
                    return Err("Recording ended because the window changed size.".to_string());
                }
                *image = frame;
                Ok(())
            },
        )
    }

    fn record<Change>(
        &self,
        mut image: RgbaImage,
        // The order of a pixel's bytes in `image`, as FFmpeg names it.
        format: &str,
        stop: &AtomicBool,
        pointer: impl Fn() -> Option<(i32, i32)>,
        // What changes the picture next and when the screen showed that, or
        // nothing by `until`.
        mut next: impl FnMut(Instant) -> Result<Option<(Instant, Kind, Change)>, String>,
        // Makes that change to the picture.
        mut apply: impl FnMut(Change, &mut RgbaImage) -> Result<(), String>,
    ) -> Result<Take, String> {
        let (width, height) = image.dimensions();
        let size = (width.next_multiple_of(2), height.next_multiple_of(2));
        let start = Instant::now();
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(error)?
            .as_secs_f64();
        let fps = self.options.fps;
        let playback = self
            .options
            .system
            .as_deref()
            .zip(self.level.clone())
            .map(|(device, level)| system::Playback::start(&self.folder, start, device, level))
            .transpose()
            .map_err(|e| {
                format!(
                    "Could not start computer audio. Check playback device and permissions. {e}"
                )
            })?;
        let started = (|| {
            let mut devices = Vec::new();
            if let Some(id) = &self.options.camera {
                devices.push(Encoder::device(
                    id,
                    true,
                    fps,
                    epoch,
                    &self.folder,
                    self.monitor.clone(),
                    None,
                )?);
            }
            if let Some(id) = &self.options.audio {
                devices.push(Encoder::device(
                    id,
                    false,
                    fps,
                    epoch,
                    &self.folder,
                    None,
                    self.mic.clone(),
                )?);
            }
            let screen = Encoder::screen(width, height, format, fps, &self.folder)?;
            Ok::<_, String>((devices, screen))
        })();
        let (mut devices, mut screen) = match started {
            Ok(started) => started,
            Err(problem) => {
                // Nothing was recorded. Whatever the inputs that did start
                // wrote goes, with the folder made for this recording.
                if let Some(playback) = playback {
                    let _ = playback.finish();
                }
                let _ = fs::remove_dir_all(&self.folder);
                return Err(problem);
            }
        };
        let interval = Duration::from_secs_f64(1. / f64::from(fps));
        let mut cursor = Vec::new();
        let mut next_sample = 0;
        let recording = (|| {
            // The file plays frame n at n / fps, so the frames written are the
            // recording's clock: exactly one for each period that passed.
            let mut written = 0u32;
            let mut write = |image: &RgbaImage, written: &mut u32| {
                let writing = Instant::now();
                screen.write(image.as_raw())?;
                STATS.write.since(writing);
                STATS.written.add();
                *written += 1;
                Ok::<_, String>(())
            };
            write(&image, &mut written)?;
            loop {
                // Sample in source time. Keep only positions inside the capture.
                if self.options.tracking {
                    let at = (start.elapsed().as_secs_f64() * fps as f64).round() as u32;
                    if at >= next_sample {
                        next_sample = at.saturating_add(fps / 10);
                        if let Some((x, y)) = pointer()
                            && (0..width as i32).contains(&x)
                            && (0..height as i32).contains(&y)
                        {
                            cursor.push([at, x as u32, y as u32]);
                        }
                        // Bound project metadata even for hours of continuous motion.
                        if cursor.len() >= 100_000 {
                            cursor = cursor.iter().step_by(2).copied().collect();
                        }
                    }
                }
                for device in &mut devices {
                    device.check()?;
                }
                if stop.load(Ordering::Acquire) {
                    break;
                }
                // A screen that does not change sends nothing. Wait two
                // periods longer than the frame is due, for a picture that is
                // on its way: one may be placed more than a period late.
                let until = start + interval.mul_f64(f64::from(written) + 3.);
                match next(until)? {
                    Some((shown, kind, change)) => {
                        let position =
                            shown.saturating_duration_since(start).as_secs_f64() * f64::from(fps);
                        let frames = match kind {
                            Kind::Picture => place(position, written, fps),
                            Kind::Pointer => place_pointer(position, written, fps),
                        };
                        match frames {
                            Some(repeats) => {
                                for _ in 0..repeats {
                                    STATS.repeated.add();
                                    write(&image, &mut written)?;
                                }
                                apply(change, &mut image)?;
                                write(&image, &mut written)?;
                            }
                            // Shown, should a repeat be needed, but not written.
                            None => {
                                if kind == Kind::Picture {
                                    STATS.surplus.add();
                                }
                                apply(change, &mut image)?;
                            }
                        }
                    }
                    None => {
                        let now = Instant::now();
                        if stop.load(Ordering::Acquire) {
                            // Stopped while waiting: there is nothing to wait for.
                            break;
                        } else if now < until {
                            thread::sleep(until - now);
                        } else {
                            STATS.repeated.add();
                            write(&image, &mut written)?;
                        }
                    }
                }
            }
            // The recording lasts as long as it ran.
            let total = (start.elapsed().as_secs_f64() * f64::from(fps)).round() as u32;
            while written < total {
                write(&image, &mut written)?;
            }
            Ok(())
        })();
        for device in &mut devices {
            device.stop_device();
        }
        screen.child.stdin.take();
        let mut problems = Vec::new();
        let system = match playback.map(system::Playback::finish) {
            Some(Ok(())) => true,
            Some(Err(e)) => {
                problems.push(format!("Computer audio failed: {e}"));
                false
            }
            None => false,
        };
        screen.finish()?;
        let frames = screen.frame_count()?;
        let mut audio = false;
        let mut camera = false;
        for mut device in devices {
            match device.finish() {
                Ok(()) if device.name == CAMERA => camera = true,
                Ok(()) => audio = true,
                Err(e) => problems.push(e),
            }
        }
        cursor.retain(|point| point[0] < frames);
        let path = Project::create(
            &self.folder,
            frames,
            fps,
            size,
            [camera, audio, system],
            cursor,
        )?;
        if let Err(problem) = recording
            && problems.is_empty()
        {
            problems.push(problem);
        }
        if !problems.is_empty() {
            return Err(format!(
                "{} Open the partial project at {}.",
                problems.join("\n"),
                path.display()
            ));
        }
        Ok(Take::Project(path))
    }
}

/// Draws the pointer on a frame and takes it off again, so that a pointer
/// moving over a still screen needs no second copy of the screen.
struct Brush {
    bgra: bool,
    /// The pointer's picture in the frame's byte order, and which one it is.
    shape: Option<(usize, RgbaImage)>,
    /// What the pointer covers on the frame, and where.
    under: Option<(i64, i64, RgbaImage)>,
}

impl Brush {
    fn new(bgra: bool) -> Self {
        Self {
            bgra,
            shape: None,
            under: None,
        }
    }

    /// The frame was replaced: there is nothing to take off it.
    fn forget(&mut self) {
        self.under = None;
    }

    fn lift(&mut self, image: &mut RgbaImage) {
        if let Some((x, y, under)) = self.under.take() {
            image::imageops::replace(image, &under, x, y);
        }
    }

    fn paint(&mut self, image: &mut RgbaImage, source: Source, pointer: Option<&Pointer>) {
        let Some(pointer) = pointer else {
            return;
        };
        let key = Arc::as_ptr(&pointer.image) as usize;
        if self.shape.as_ref().is_none_or(|(shape, _)| *shape != key) {
            let mut shape = RgbaImage::clone(&pointer.image);
            if self.bgra {
                for pixel in shape.pixels_mut() {
                    pixel.0.swap(0, 2);
                }
            }
            self.shape = Some((key, shape));
        }
        let Some((_, shape)) = &self.shape else {
            return;
        };
        let x = i64::from(pointer.x) - i64::from(source.origin.0) - i64::from(source.region.x);
        let y = i64::from(pointer.y) - i64::from(source.origin.1) - i64::from(source.region.y);
        // Keep the part of the frame the pointer is about to cover.
        let (left, top) = (x.max(0), y.max(0));
        let right = (x + i64::from(shape.width())).min(i64::from(image.width()));
        let bottom = (y + i64::from(shape.height())).min(i64::from(image.height()));
        if left >= right || top >= bottom {
            return;
        }
        let under = image::imageops::crop_imm(
            image,
            left as u32,
            top as u32,
            (right - left) as u32,
            (bottom - top) as u32,
        )
        .to_image();
        self.under = Some((left, top, under));
        image::imageops::overlay(image, shape, x, y);
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // A recording given up before it began leaves no empty folder among
        // the person's recordings. A folder that holds anything stays.
        let _ = fs::remove_dir(&self.folder);
    }
}

struct Encoder {
    child: Child,
    log: File,
    name: &'static str,
}

impl Encoder {
    fn start(command: &mut Command, name: &'static str) -> Result<Self, String> {
        let log = tempfile::tempfile().map_err(error)?;
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log.try_clone().map_err(error)?)
            .spawn()
            .map_err(unavailable)?;
        Ok(Self { child, log, name })
    }

    fn screen(
        width: u32,
        height: u32,
        format: &str,
        fps: u32,
        folder: &Path,
    ) -> Result<Self, String> {
        let mut cmd = encoder();
        // Only the screen needs a final frame count. A long stats period on
        // interactive device inputs would also delay FFmpeg reading Stop.
        cmd.args(["-progress", "pipe:1", "-stats_period", "3600"]);
        cmd.args([
            "-f",
            "rawvideo",
            "-pixel_format",
            format,
            "-video_size",
            &format!("{width}x{height}"),
            "-framerate",
            &fps.to_string(),
            "-i",
            "pipe:0",
        ]);
        // Frame n plays at n / fps: the recorder writes one frame for each
        // period, so nothing here measures time or changes the frame rate.
        cmd.args(["-an", "-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2"]);
        codec(&mut cmd, fps);
        Self::start(cmd.arg(folder.join(SCREEN)), SCREEN)
    }

    fn device(
        id: &str,
        camera: bool,
        fps: u32,
        epoch: f64,
        folder: &Path,
        monitor: Option<Monitor>,
        mic: Option<Arc<AtomicU8>>,
    ) -> Result<Self, String> {
        let mut cmd = encoder();
        cmd.args(["-stats_period", "0.05", "-use_wallclock_as_timestamps", "1"]);
        Self::device_input(&mut cmd, id, camera)?;
        if camera {
            video(
                &mut cmd,
                fps,
                epoch,
                "scale=640:360:force_original_aspect_ratio=decrease,pad=640:360:(ow-iw)/2:(oh-ih)/2,setsar=1",
            );
        } else {
            cmd.args([
                "-vn",
                "-af",
                &format!("asetpts=PTS-{epoch:.6}/TB,aresample=48000:async=1:first_pts=0"),
                "-c:a",
                "aac",
                "-b:a",
                "160k",
            ]);
        }
        let name = if camera { CAMERA } else { AUDIO };
        cmd.arg(folder.join(name));
        if let Some(monitor) = monitor {
            return Self::monitored_camera(cmd, monitor);
        }
        if let Some(level) = mic {
            return Self::monitored_mic(cmd, level);
        }
        if camera {
            return Self::watched(cmd, name);
        }
        Self::start(&mut cmd, name)
    }

    /// Gives a recording a second, tiny output that Splice reads. FFmpeg
    /// stops only when it is told to. Were Splice to end without telling it,
    /// a webcam recorded without its monitor would be recorded for good. Now
    /// that output breaks, and FFmpeg finishes the file and ends, as it does
    /// for a webcam with its monitor and for a microphone with its meter.
    fn watch(cmd: &mut Command) {
        cmd.args([
            "-map",
            "0:v:0",
            "-vf",
            "fps=2,scale=16:8",
            "-pix_fmt",
            "gray",
            "-f",
            "rawvideo",
            "-flush_packets",
            "1",
            "pipe:1",
        ]);
    }

    fn watched(mut cmd: Command, name: &'static str) -> Result<Self, String> {
        Self::watch(&mut cmd);
        let mut encoder = Self::start(&mut cmd, name)?;
        let mut output = encoder.child.stdout.take().ok_or("No webcam output.")?;
        thread::Builder::new()
            .spawn(move || {
                let _ = std::io::copy(&mut output, &mut std::io::sink());
            })
            .map_err(error)?;
        Ok(encoder)
    }

    fn monitored_mic(mut cmd: Command, level: Arc<AtomicU8>) -> Result<Self, String> {
        // Tap the same input as the AAC track, even on exclusive devices.
        cmd.args([
            "-map",
            "0:a:0",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-f",
            "s16le",
            "-flush_packets",
            "1",
            "pipe:1",
        ]);
        let mut encoder = Self::start(&mut cmd, AUDIO)?;
        let mut output = encoder.child.stdout.take().ok_or("No mic meter output.")?;
        thread::Builder::new()
            .spawn(move || {
                let mut chunk = [0; 1600];
                while output.read_exact(&mut chunk).is_ok() {
                    level.fetch_max(preview::level(&chunk), Ordering::Relaxed);
                }
            })
            .map_err(error)?;
        Ok(encoder)
    }

    fn monitored_camera(mut cmd: Command, monitor: Monitor) -> Result<Self, String> {
        // A second output from the same input also works with exclusive webcams.
        cmd.args(["-map", "0:v:0", "-vf", "setpts=PTS-STARTPTS,fps=8,scale=320:180:force_original_aspect_ratio=decrease,pad=320:180:(ow-iw)/2:(oh-ih)/2",
            "-pix_fmt", "rgba", "-f", "rawvideo", "-flush_packets", "1", "pipe:1"]);
        let mut encoder = Self::start(&mut cmd, CAMERA)?;
        let output = encoder
            .child
            .stdout
            .take()
            .ok_or("No webcam monitor output.")?;
        thread::Builder::new()
            .spawn(move || {
                if let Err(e) = monitor.read(output) {
                    eprintln!("Could not read the webcam monitor: {e}");
                }
            })
            .map_err(error)?;
        Ok(encoder)
    }

    fn device_input(cmd: &mut Command, id: &str, camera: bool) -> Result<(), String> {
        if id.is_empty() || id.contains(':') {
            return Err(
                "Cannot identify this input. Refresh the device list and try again.".into(),
            );
        }
        #[cfg(windows)]
        {
            let kind = if camera { "video" } else { "audio" };
            cmd.args(["-f", "dshow", "-rtbufsize", "128M"]);
            if !camera {
                cmd.args(["-audio_buffer_size", "50"]);
            }
            cmd.arg("-i").arg(format!("{kind}={id}"));
        }
        #[cfg(target_os = "macos")]
        {
            cmd.args(["-f", "avfoundation"]);
            if camera {
                cmd.args(["-framerate", "30"]);
            }
            cmd.arg("-i").arg(if camera {
                format!("{id}:none")
            } else {
                format!("none:{id}")
            });
        }
        Ok(())
    }

    fn problem(&mut self, reason: impl std::fmt::Display) -> String {
        let mut log = String::new();
        if let Err(e) = self
            .log
            .rewind()
            .and_then(|_| (&mut self.log).take(2048).read_to_string(&mut log))
        {
            log = error(e);
        }
        format!(
            "Could not record {} ({reason}). Check permissions, devices and FFmpeg. {}",
            self.name,
            log.trim()
        )
    }

    fn check(&mut self) -> Result<(), String> {
        if let Some(status) = self.child.try_wait().map_err(error)? {
            return Err(self.problem(status));
        }
        Ok(())
    }

    fn write(&mut self, frame: &[u8]) -> Result<(), String> {
        self.child
            .stdin
            .as_mut()
            .ok_or("Screen encoder closed.")?
            .write_all(frame)
            .map_err(|e| self.problem(e))
    }

    fn stop_device(&mut self) {
        if let Some(mut input) = self.child.stdin.take() {
            let _ = input.write_all(b"q\n");
        }
    }

    fn finish(&mut self) -> Result<(), String> {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().map_err(error)? {
                if !status.success() {
                    return Err(self.problem(status));
                }
                return Ok(());
            }
            if start.elapsed() > Duration::from_secs(15) {
                return Err(self.problem("stop timed out"));
            }
            thread::sleep(Duration::from_millis(30));
        }
    }

    fn frame_count(&mut self) -> Result<u32, String> {
        let mut progress = String::new();
        self.child
            .stdout
            .take()
            .ok_or("No encoder output.")?
            .read_to_string(&mut progress)
            .map_err(error)?;
        let last = |name: &str| {
            progress
                .lines()
                .rev()
                .find_map(|line| line.strip_prefix(name))
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0)
        };
        STATS
            .encoder_repeated
            .store(last("dup_frames="), Ordering::Relaxed);
        STATS
            .encoder_dropped
            .store(last("drop_frames="), Ordering::Relaxed);
        progress
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix("frame="))
            .and_then(|s| s.trim().parse().ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| self.problem("no frames received"))
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn encoder() -> Command {
    let mut command = project::ffmpeg();
    // Timestamp every input against the same clock, including device startup
    // latency and time when a static desktop supplies no new frames.
    command.args(["-v", "error", "-n", "-copyts", "-abort_on", "empty_output"]);
    command
}

/// Where a picture goes that the screen showed `position` frames into the
/// recording, when `written` frames are in the file: after so many repeats of
/// the picture before it, or nowhere, when it is one too many.
///
/// Pictures go in one after the other for as long as they are within three
/// quarters of a frame of their time, and 8 ms more: a display beside one
/// with another refresh rate is given times that far off. A screen whose
/// clock runs a little off the recording's then costs one repeated or
/// left-out frame now and then, never a run of them each time a picture comes
/// close to a frame's edge. A picture further off is put back at its time.
fn place(position: f64, written: u32, fps: u32) -> Option<u32> {
    let allowed = 0.75 + 0.008 * f64::from(fps);
    let early_or_late = position - 0.5 - f64::from(written);
    if early_or_late < -allowed {
        return None;
    }
    if early_or_late < allowed {
        return Some(0);
    }
    Some((early_or_late + 0.25).floor() as u32)
}

/// Where the pointer goes that was seen to have moved over a picture that
/// stays. It takes a frame only once that frame's time has passed with no
/// picture for it. Before that the picture on its way keeps the frame and
/// shows the pointer too: a move given a frame of its own there would push
/// that picture one frame on, and soon another out.
fn place_pointer(position: f64, written: u32, fps: u32) -> Option<u32> {
    if position < f64::from(written) + 1. {
        return None;
    }
    place(position, written, fps)
}

/// What changes the picture: a new one of the screen, or the pointer alone
/// having moved over the one that is there.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Picture,
    Pointer,
}

fn video(cmd: &mut Command, fps: u32, epoch: f64, filter: &str) {
    cmd.args([
        "-an",
        "-vf",
        &format!("setpts=PTS-{epoch:.6}/TB,fps={fps}:start_time=0,{filter}"),
    ]);
    codec(cmd, fps);
}

fn codec(cmd: &mut Command, fps: u32) {
    cmd.args([
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-crf",
        "18",
        "-pix_fmt",
        "yuv420p",
        "-g",
        &(2 * fps).to_string(),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn directshow_uses_device_aliases_not_names_with_colons() {
        let mut inputs = Inputs::default();
        devices(
            r#"[dshow @ stub] "Mic In (Wave:XLR)" (audio)
[dshow @ stub]   Alternative name "@device_cm_audio"
[dshow @ stub] "Camera:1" (video)
[dshow @ stub]   Alternative name "@device_pnp_video"
[dshow @ stub] "Other microphone" (audio)"#,
            &mut inputs,
        );
        assert_eq!(
            inputs.audio[0],
            ("@device_cm_audio".into(), "Mic In (Wave:XLR)".into())
        );
        assert_eq!(
            inputs.camera[0],
            ("@device_pnp_video".into(), "Camera:1".into())
        );
        assert_eq!(inputs.audio[1].0, "Other microphone");
    }

    /// Writes pictures shown at `shown` (in frames) and counts the repeats
    /// and the pictures left out.
    fn placed(shown: impl Iterator<Item = f64>) -> (u32, u32, u32) {
        let (mut written, mut repeats, mut left_out) = (1, 0, 0);
        for position in shown {
            match place(position, written, 60) {
                Some(n) => {
                    repeats += n;
                    written += n + 1;
                }
                None => left_out += 1,
            }
        }
        (written, repeats, left_out)
    }

    #[test]
    fn pictures_that_come_unevenly_each_get_a_frame_of_their_own() {
        // One picture a frame, each up to 0.4 of a frame early or late, as a
        // 175 Hz display gives a 60 fps recording.
        let wobble = [0., 0.35, -0.3, 0.4, -0.4, 0.1];
        let shown = (1..600).map(|i| f64::from(i) + 0.5 + wobble[i as usize % 6]);
        assert_eq!(placed(shown), (600, 0, 0));
    }

    #[test]
    fn pictures_picked_unevenly_with_times_a_little_off_each_get_a_frame() {
        // 72 pictures a second into 60 frames: the one picked is up to 0.83
        // of a frame late in its turn. On a display beside a faster one its
        // time is off by half a frame more, as steadied stamps still are.
        let late = [0., 0.17, 0.33, 0.5, 0.67, 0.83];
        let off = [0., 0.5, -0.1, 0., 0.55, 0.1, -0.15];
        let shown =
            (1..600).map(|i| f64::from(i) + 0.5 + late[i as usize % 6] + off[i as usize % 7] - 0.6);
        assert_eq!(placed(shown), (600, 0, 0));
    }

    #[test]
    fn the_pointer_alone_takes_no_frame_from_a_picture_on_its_way() {
        // A picture a frame, each a little late in its turn, and between two
        // of them, every third frame, the pointer seen to have moved.
        let (mut written, mut repeats, mut left_out) = (1, 0, 0);
        for i in 1..600 {
            let picture = f64::from(i) + 0.5 + [0., 0.2, 0.35][i as usize % 3];
            if i % 3 == 0 {
                let pointer = picture - 0.1;
                if let Some(n) = place_pointer(pointer, written, 60) {
                    written += n + 1;
                }
            }
            match place(picture, written, 60) {
                Some(n) => {
                    repeats += n;
                    written += n + 1;
                }
                None => left_out += 1,
            }
        }
        // At most the first pointer takes a frame, while the pictures find
        // their place among the frames.
        assert!(written <= 601, "{written} frames for 600 pictures");
        assert_eq!((repeats, left_out), (0, 0));
    }

    #[test]
    fn the_pointer_alone_over_a_still_screen_gets_a_frame_each_time() {
        // Sixty moves a second and nothing else, whatever their place within
        // a frame: each is in a frame of its own, or in the repeat before it.
        for start in [0., 0.1, 0.3, 0.45, 0.55, 0.8, 0.95] {
            let (mut written, mut shown) = (1u32, 0);
            let mut waiting = false;
            for i in 1..600 {
                let position = f64::from(i) + start + [0., 0.04, -0.04][i as usize % 3];
                match place_pointer(position, written, 60) {
                    Some(n) => {
                        // A repeat shows the move that was waiting.
                        shown += 1 + u32::from(waiting && n > 0);
                        written += n + 1;
                        waiting = false;
                    }
                    None => waiting = true,
                }
            }
            assert!(shown >= 597, "{shown} of 599 moves shown from {start}");
            assert!(written.abs_diff(600) <= 2, "{written} frames from {start}");
        }
    }

    #[test]
    fn a_screen_slower_or_faster_than_the_recording_keeps_its_time() {
        // 58.3 pictures a second into 60 frames: one repeat for each frame
        // the screen falls behind, and the file as long as the time that passed.
        let shown = (1..583).map(|i| f64::from(i) * 60. / 58.3 + 0.5);
        let (written, repeats, left_out) = placed(shown);
        assert!(written.abs_diff(600) <= 1, "{written} frames");
        assert!((16..=18).contains(&repeats), "{repeats} repeats");
        assert_eq!(left_out, 0);
        // 61 pictures a second: one left out a second, and none repeated.
        let shown = (1..610).map(|i| f64::from(i) * 60. / 61. + 0.5);
        let (written, repeats, left_out) = placed(shown);
        assert!(written.abs_diff(600) <= 1, "{written} frames");
        assert_eq!(repeats, 0);
        assert!((9..=11).contains(&left_out), "{left_out} left out");
    }

    #[test]
    fn a_picture_after_a_still_screen_lands_at_its_time() {
        // Ten frames in the file, and the next picture shown at frame 100.
        assert_eq!(place(100.5, 10, 60), Some(90));
        assert_eq!(place(100.5, 10, 30), Some(90));
    }

    #[test]
    fn the_pointer_is_drawn_and_taken_off_without_a_copy_of_the_frame() {
        let source = Source {
            region: crate::recording::Region {
                x: 0,
                y: 0,
                width: 6,
                height: 4,
            },
            dimensions: (6, 4),
            origin: (0, 0),
        };
        let clean = RgbaImage::from_fn(6, 4, |x, y| image::Rgba([x as u8, y as u8, 9, 255]));
        let red = Arc::new(RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255])));
        let at = |x, y| Pointer {
            image: red.clone(),
            x,
            y,
        };
        for bgra in [false, true] {
            let drawn = if bgra {
                [0, 0, 255, 255]
            } else {
                [255, 0, 0, 255]
            };
            let mut brush = Brush::new(bgra);
            let mut image = clean.clone();
            brush.paint(&mut image, source, Some(&at(1, 1)));
            assert_eq!(image.get_pixel(2, 2).0, drawn);
            // It moves, partly off the frame: the first place is as it was.
            brush.lift(&mut image);
            brush.paint(&mut image, source, Some(&at(5, -1)));
            assert_eq!(image.get_pixel(5, 0).0, drawn);
            assert_eq!(image.get_pixel(2, 2), clean.get_pixel(2, 2));
            // It leaves: the whole frame is as it was.
            brush.lift(&mut image);
            brush.paint(&mut image, source, None);
            assert_eq!(image, clean);
        }
    }

    // Play a moving test pattern at (100,100) on the primary screen.
    // Exercise the real desktop stream, including high-refresh displays.
    #[cfg(windows)]
    #[test]
    #[ignore = "requires SPLICE_TEST_MOTION, a visible moving pattern and FFmpeg"]
    fn moving_region_keeps_changing_until_stop() {
        use crate::recording::{Output, Region, begin, join};
        let Ok(fps) = std::env::var("SPLICE_TEST_MOTION") else {
            return;
        };
        let fps: u32 = fps.parse().unwrap();
        let monitor = xcap::Monitor::from_point(0, 0).unwrap();
        let source = Source {
            region: Region {
                x: 100,
                y: 100,
                width: 240,
                height: 136,
            },
            dimensions: (monitor.width().unwrap(), monitor.height().unwrap()),
            origin: (0, 0),
        };
        let folder = tempfile::tempdir().unwrap();
        let sound = std::env::var_os("SPLICE_TEST_SOUND").is_some();
        let playback = sound.then(|| {
            system::playing(|| false)
                .unwrap()
                .into_iter()
                .next()
                .expect("no playing device")
        });
        let options =
            serde_json::from_value(serde_json::json!({"fps":fps,"system":playback})).unwrap();
        let capture = Capture::new(folder.path().to_owned(), options).unwrap();
        let run = begin(
            monitor.id().unwrap(),
            source,
            false,
            None,
            Output::Project(capture),
        )
        .unwrap();
        thread::sleep(Duration::from_secs(2));
        run.stop.store(true, Ordering::Release);
        let Take::Project(path) = join(run.worker).unwrap() else {
            panic!("expected project")
        };
        if sound {
            let audio = ffmpeg()
                .args(["-v", "error", "-i"])
                .arg(path.with_file_name(project::SYSTEM))
                .args(["-ar", "8000", "-ac", "1", "-f", "s16le", "-"])
                .output()
                .unwrap();
            assert!(audio.status.success());
            assert!(audio.stdout.len().abs_diff(32000) < 3200);
            for part in audio.stdout.chunks_exact(8000) {
                assert!(
                    part.chunks_exact(2)
                        .any(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs() > 30),
                    "silent audio"
                );
            }
        }
        let data = ffmpeg()
            .args(["-v", "error", "-i"])
            .arg(path.with_file_name(crate::project::SCREEN))
            .args([
                "-vf",
                "scale=32:18",
                "-pix_fmt",
                "gray",
                "-f",
                "rawvideo",
                "-",
            ])
            .output()
            .unwrap();
        assert!(data.status.success());
        let frames: Vec<_> = data.stdout.chunks_exact(32 * 18).collect();
        assert!(
            frames.len().abs_diff(2 * fps as usize) <= 5,
            "{} frames",
            frames.len()
        );
        for part in frames.chunks_exact(fps as usize / 2) {
            let changes = part
                .windows(2)
                .filter(|pair| {
                    pair[0]
                        .iter()
                        .zip(pair[1])
                        .any(|(a, b)| a.abs_diff(*b) > 12)
                })
                .count();
            assert!(changes >= 4, "only {changes} changes in half a second");
        }
    }

    // Records scripts/smoothness/pattern.html for scripts/smoothness/measure.js.
    // SPLICE_MEASURE is "fps;x,y,width,height;seconds;folder": the area in
    // pixels of the whole desktop, with a width of 0 for the display at x,y.
    // scripts/smoothness/README.md has the steps.
    #[cfg(windows)]
    #[test]
    #[ignore = "requires SPLICE_MEASURE, the moving pattern on screen and FFmpeg"]
    fn measure_a_recording_of_the_moving_pattern() {
        use crate::recording::{Output, Region, begin, join};
        let Ok(plan) = std::env::var("SPLICE_MEASURE") else {
            return;
        };
        let parts: Vec<_> = plan.split(';').collect();
        let fps: u32 = parts[0].parse().unwrap();
        let area: Vec<i32> = parts[1].split(',').map(|n| n.parse().unwrap()).collect();
        let seconds: f64 = parts[2].parse().unwrap();
        let monitor = xcap::Monitor::from_point(area[0], area[1]).unwrap();
        let origin = (monitor.x().unwrap(), monitor.y().unwrap());
        let dimensions = (monitor.width().unwrap(), monitor.height().unwrap());
        let region = if area[2] == 0 {
            Region {
                x: 0,
                y: 0,
                width: dimensions.0,
                height: dimensions.1,
            }
        } else {
            Region {
                x: (area[0] - origin.0) as u32,
                y: (area[1] - origin.1) as u32,
                width: area[2] as u32,
                height: area[3] as u32,
            }
        };
        let source = Source {
            region,
            dimensions,
            origin,
        };
        // A fifth part, "window", records the pattern's own window instead.
        let window = (parts.get(4) == Some(&"window")).then(|| {
            xcap::Window::all()
                .unwrap()
                .into_iter()
                .find(|w| {
                    w.title()
                        .is_ok_and(|t| t.starts_with("Splice motion pattern"))
                })
                .expect("the pattern's window is not open")
                .id()
                .unwrap()
        });
        let options =
            serde_json::from_value(serde_json::json!({ "fps": fps, "window": window })).unwrap();
        let capture = Capture::new(PathBuf::from(parts[3]), options).unwrap();
        // A fifth part, "pointer", moves a magenta square of its own across
        // the area at 600 pixels a second, for a screen that does not change.
        // "both" moves a cyan one along the foot of the area, under the
        // moving pattern, whose code it must not cover.
        let both = parts.get(4) == Some(&"both");
        if both || parts.get(4) == Some(&"pointer") {
            let colour = if both {
                [0, 255, 255, 255]
            } else {
                [255, 0, 255, 255]
            };
            let square = Arc::new(RgbaImage::from_pixel(24, 24, image::Rgba(colour)));
            let began = Instant::now();
            let down = if both { region.height as i32 - 60 } else { 100 };
            let corner = (
                origin.0 + region.x as i32 + 40,
                origin.1 + region.y as i32 + down,
            );
            *crate::recording::TEST_POINTER.lock().unwrap() = Some(Box::new(move || {
                let moved = (began.elapsed().as_secs_f64() * 600.) as i32 % 1000;
                Some(Pointer {
                    image: square.clone(),
                    x: corner.0 + moved,
                    y: corner.1,
                })
            }));
        }
        let folder = capture.folder.clone();
        STATS.take();
        let run = begin(
            monitor.id().unwrap(),
            source,
            true,
            None,
            Output::Project(capture),
        )
        .unwrap();
        thread::sleep(Duration::from_secs_f64(seconds));
        run.stop.store(true, Ordering::Release);
        join(run.worker).unwrap();
        fs::write(
            folder.join("stats.json"),
            serde_json::to_vec_pretty(&STATS.take()).unwrap(),
        )
        .unwrap();
        println!("{}", folder.display());
    }

    // Only run with an explicitly named test output, e.g. a virtual cable.
    #[test]
    #[ignore = "requires SPLICE_TEST_OUTPUT, FFmpeg and a float playback device"]
    fn selected_playback_tone_reaches_project() {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let Ok(name) = std::env::var("SPLICE_TEST_OUTPUT") else {
            return;
        };
        let host = cpal::default_host();
        let device = host
            .output_devices()
            .unwrap()
            .find(|d| d.description().is_ok_and(|desc| desc.name() == name))
            .unwrap();
        let config = device.default_output_config().unwrap();
        let rate = config.sample_rate() as f32;
        let channels = config.channels() as usize;
        let mut phase = 0.0_f32;
        let tone = device
            .build_output_stream(
                config.into(),
                move |data: &mut [f32], _| {
                    for frame in data.chunks_exact_mut(channels) {
                        frame.fill(0.025 * phase.sin());
                        phase =
                            (phase + std::f32::consts::TAU * 997.0 / rate) % std::f32::consts::TAU;
                    }
                },
                |e| panic!("{e}"),
                None,
            )
            .unwrap();
        let folder = tempfile::tempdir().unwrap();
        tone.play().unwrap();
        let source = match std::env::var("SPLICE_TEST_MIX") {
            Ok(mix) => {
                system::devices()
                    .unwrap()
                    .into_iter()
                    .find(|(id, name)| id.starts_with("input:") && name == &mix)
                    .unwrap()
                    .0
            }
            Err(_) => {
                let playing = system::playing(|| false).unwrap();
                let output = format!("output:{}", device.id().unwrap());
                assert!(playing.contains(&output), "could not find playing output");
                output
            }
        };
        assert!(
            system::devices()
                .unwrap()
                .iter()
                .any(|(id, _)| id == &source)
        );
        let options =
            serde_json::from_value(serde_json::json!({"fps":30,"system":source})).unwrap();
        let capture = Capture::new(folder.path().to_owned(), options).unwrap();
        let stop = AtomicBool::new(false);
        let detected = std::cell::Cell::new(false);
        let testing = Instant::now();
        system::test(
            &source,
            || detected.get() || testing.elapsed() > Duration::from_secs(2),
            |level| {
                detected.set(level > 0);
                Ok(())
            },
        )
        .unwrap();
        assert!(detected.get(), "test meter did not see the tone");
        let start = Instant::now();
        capture
            .record(
                RgbaImage::new(160, 90),
                "rgba",
                &stop,
                || None,
                |_| {
                    stop.store(
                        start.elapsed() >= Duration::from_millis(800),
                        Ordering::Release,
                    );
                    Ok(None::<(Instant, Kind, ())>)
                },
                |_, _| Ok(()),
            )
            .unwrap();
        drop(tone);
        assert!(capture.level.as_ref().unwrap().load(Ordering::Relaxed) > 0);
        let pcm = ffmpeg()
            .args(["-v", "error", "-i"])
            .arg(capture.folder.join(project::SYSTEM))
            .args(["-ac", "1", "-ar", "8000", "-f", "f32le", "-"])
            .output()
            .unwrap();
        assert!(pcm.status.success());
        let samples: Vec<_> = pcm
            .stdout
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
            .collect();
        let mut peak = 0.0_f32;
        for block in samples.chunks_exact(800) {
            let (mut x, mut y) = (0., 0.);
            for (i, s) in block.iter().enumerate() {
                let angle = i as f32 * std::f32::consts::TAU * 997. / 8000.;
                x += s * angle.cos();
                y += s * angle.sin();
            }
            peak = peak.max(x.hypot(y) / 400.);
        }
        assert!(peak > 0.001, "missing 997 Hz tone, amplitude {peak}");
    }

    #[test]
    #[ignore = "requires FFmpeg with H.264"]
    fn a_webcam_without_its_monitor_ends_when_splice_is_gone() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(CAMERA);
        let mut cmd = encoder();
        cmd.args(["-re", "-f", "lavfi", "-i", "testsrc=size=640x360:rate=30"]);
        cmd.args(["-c:v", "libx264", "-preset", "ultrafast"]);
        cmd.args(["-pix_fmt", "yuv420p"]).arg(&file);
        Encoder::watch(&mut cmd);
        let mut encoder = Encoder::start(&mut cmd, CAMERA).unwrap();
        thread::sleep(Duration::from_millis(1500));
        // What is left of Splice when it crashes: its ends of the pipes close.
        drop(encoder.child.stdin.take());
        drop(encoder.child.stdout.take());
        let gone = Instant::now();
        while encoder.child.try_wait().unwrap().is_none() {
            assert!(
                gone.elapsed() < Duration::from_secs(5),
                "FFmpeg still records"
            );
            thread::sleep(Duration::from_millis(50));
        }
        // The file was finished, so what was recorded until then plays.
        let bytes = fs::read(&file).unwrap();
        assert!(bytes.windows(4).any(|w| w == b"moov"));
    }

    #[test]
    fn a_recording_that_cannot_start_leaves_no_folder_behind() {
        let root = tempfile::tempdir().unwrap();
        let left = || fs::read_dir(root.path()).unwrap().count();
        // Given up before anything was recorded, as when the display is gone.
        let options = || serde_json::from_str(r#"{"fps":30,"camera":"no:such"}"#).unwrap();
        drop(Capture::new(root.path().to_owned(), options()).unwrap());
        assert_eq!(left(), 0);
        // The webcam cannot be opened: nothing was recorded either.
        let capture = Capture::new(root.path().to_owned(), options()).unwrap();
        let result = capture.record(
            RgbaImage::new(16, 16),
            "rgba",
            &AtomicBool::new(true),
            || None,
            |_| Ok(None::<(Instant, Kind, ())>),
            |_, _| Ok(()),
        );
        assert!(result.is_err());
        drop(capture);
        assert_eq!(left(), 0);
    }

    #[test]
    #[ignore = "requires FFmpeg with H.264"]
    fn capture_work_fits_inside_the_frame_budget() {
        let folder = tempfile::tempdir().unwrap();
        let capture = Capture::new(
            folder.path().to_owned(),
            serde_json::from_str(r#"{"fps":20}"#).unwrap(),
        )
        .unwrap();
        let stop = AtomicBool::new(false);
        let mut count = 0;
        let start = Instant::now();
        capture
            .record(
                RgbaImage::new(160, 90),
                "rgba",
                &stop,
                || None,
                |_| {
                    thread::sleep(Duration::from_millis(16));
                    count += 1;
                    stop.store(start.elapsed() >= Duration::from_secs(1), Ordering::Release);
                    Ok(Some((
                        Instant::now(),
                        Kind::Picture,
                        RgbaImage::from_pixel(160, 90, image::Rgba([count, 0, 0, 255])),
                    )))
                },
                |frame, image| {
                    *image = frame;
                    Ok(())
                },
            )
            .unwrap();
        assert!(count >= 18, "only {count} screen updates per second");
    }

    #[test]
    #[ignore = "requires FFmpeg with H.264"]
    fn static_screen_keeps_elapsed_time_and_pads_odd_sizes() {
        let folder = tempfile::tempdir().unwrap();
        let capture = Capture::new(
            folder.path().to_owned(),
            Options {
                window: None,
                fps: 20,
                audio: None,
                camera: None,
                monitor: false,
                tracking: true,
                system: None,
            },
        )
        .unwrap();
        let stop = AtomicBool::new(false);
        let take = capture
            .record(
                RgbaImage::new(161, 91),
                "rgba",
                &stop,
                || Some((45, 70)),
                |_| {
                    thread::sleep(Duration::from_millis(400));
                    stop.store(true, Ordering::Release);
                    Ok(None::<(Instant, Kind, ())>)
                },
                |_, _| Ok(()),
            )
            .unwrap();
        let Take::Project(path) = take else {
            panic!("expected video project")
        };
        let info: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(info["width"], 162);
        assert_eq!(info["height"], 92);
        assert_eq!(info["cursor"][0][1], 45);
        assert_eq!(info["cursor"][0][2], 70);
        assert!(info["frames"].as_u64().unwrap() >= 7, "{info}");
    }

    #[test]
    #[ignore = "requires FFmpeg with AAC"]
    fn mic_meter_and_audio_track_share_a_single_input() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(AUDIO);
        let mut cmd = encoder();
        cmd.args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-c:a",
            "aac",
        ])
        .arg(&path);
        let level = Arc::new(AtomicU8::new(0));
        let mut mic = Encoder::monitored_mic(cmd, level.clone()).unwrap();
        mic.finish().unwrap();
        assert!(level.load(Ordering::Relaxed) > 50);
        assert!(fs::metadata(path).unwrap().len() > 0);
    }

    #[test]
    #[ignore = "requires FFmpeg with H.264"]
    fn camera_monitor_and_recording_share_a_single_input() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join(CAMERA);
        let mut cmd = encoder();
        cmd.args([
            "-f",
            "lavfi",
            "-i",
            "color=red:size=640x360:rate=20:duration=1",
        ]);
        video(&mut cmd, 20, 0., "setsar=1");
        cmd.arg(&path);
        let monitor = Monitor::default();
        let mut camera = Encoder::monitored_camera(cmd, monitor.clone()).unwrap();
        camera.finish().unwrap();
        let pixels = monitor.take().unwrap();
        assert_eq!(pixels.len(), 320 * 180 * 4);
        assert!(pixels[0] > 200 && pixels[1] < 10);
        assert!(monitor.take().unwrap().is_empty());
        assert!(fs::metadata(path).unwrap().len() > 0);
    }
}
