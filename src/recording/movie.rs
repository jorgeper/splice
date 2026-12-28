use super::{Captured, Pointer, Source, Take, cut, draw_pointer, stats::STATS};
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
    ) -> Result<Take, String> {
        let mut area = first;
        let mut initial = area.clone();
        draw_pointer(&mut initial, source, pointer.as_ref());
        self.record(
            initial,
            stop,
            || {
                let (x, y) = crate::platform::pointer().ok()?;
                Some((
                    ((x - source.origin.0) as f64 * self.scale.0) as i32 - source.region.x as i32,
                    ((y - source.origin.1) as f64 * self.scale.1) as i32 - source.region.y as i32,
                ))
            },
            || {
                let captured = match frames
                    .recv_timeout(Duration::from_secs_f64(1. / f64::from(self.options.fps)))
                {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => return Ok(None),
                    Err(RecvTimeoutError::Disconnected) if stop.load(Ordering::Acquire) => {
                        return Ok(None);
                    }
                    Err(_) => return Err("The display stopped sending frames.".into()),
                };
                let preparing = Instant::now();
                if let Some(frame) = captured.frame {
                    STATS.received.add();
                    area = cut(frame, source)?;
                }
                let mut image = area.clone();
                draw_pointer(&mut image, source, captured.pointer.as_ref());
                STATS.prepare.since(preparing);
                Ok(Some(image))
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
        self.record(
            first,
            stop,
            || {
                let (x, y) = crate::platform::pointer().ok()?;
                Some((
                    ((x - window.x().ok()?) as f64 * scale.0) as i32,
                    ((y - window.y().ok()?) as f64 * scale.1) as i32,
                ))
            },
            || {
                if window.is_minimized().map_err(error)? {
                    return Err("The recorded window was minimized.".into());
                }
                window.capture_image().map(Some).map_err(error)
            },
        )
    }

    fn record(
        &self,
        mut image: RgbaImage,
        stop: &AtomicBool,
        pointer: impl Fn() -> Option<(i32, i32)>,
        mut next: impl FnMut() -> Result<Option<RgbaImage>, String>,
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
        let mut screen = Encoder::screen(width, height, fps, epoch, &self.folder)?;
        let interval = Duration::from_secs_f64(1. / f64::from(fps));
        let mut cursor = Vec::new();
        let mut next_sample = 0;
        let recording = (|| {
            let mut deadline = Instant::now();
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
                let writing = Instant::now();
                screen.write(image.as_raw())?;
                STATS.write.since(writing);
                STATS.written.add();
                for device in &mut devices {
                    device.check()?;
                }
                if stop.load(Ordering::Acquire) {
                    break;
                }
                if let Some(frame) = next()? {
                    if frame.dimensions() != (width, height) {
                        return Err("Recording ended because the window changed size.".to_string());
                    }
                    image = frame;
                }
                // Capture and encoding share one budget. Skip missed deadlines
                // instead of accumulating drift or sending a burst of stale frames.
                deadline += interval;
                let now = Instant::now();
                if now > deadline + interval {
                    STATS.overrun.add();
                    deadline = now;
                }
                thread::sleep(deadline.saturating_duration_since(now));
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
        fps: u32,
        epoch: f64,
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
            "rgba",
            "-video_size",
            &format!("{width}x{height}"),
            "-framerate",
            &fps.to_string(),
            "-use_wallclock_as_timestamps",
            "1",
            "-i",
            "pipe:0",
        ]);
        video(&mut cmd, fps, epoch, "pad=ceil(iw/2)*2:ceil(ih/2)*2");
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
        Self::start(&mut cmd, name)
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

fn video(cmd: &mut Command, fps: u32, epoch: f64, filter: &str) {
    cmd.args([
        "-an",
        "-vf",
        &format!("setpts=PTS-{epoch:.6}/TB,fps={fps}:start_time=0,{filter}"),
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
        let options = serde_json::from_value(serde_json::json!({ "fps": fps })).unwrap();
        let capture = Capture::new(PathBuf::from(parts[3]), options).unwrap();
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
                &stop,
                || None,
                || {
                    stop.store(
                        start.elapsed() >= Duration::from_millis(800),
                        Ordering::Release,
                    );
                    Ok(None)
                },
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
                &stop,
                || None,
                || {
                    thread::sleep(Duration::from_millis(16));
                    count += 1;
                    stop.store(start.elapsed() >= Duration::from_secs(1), Ordering::Release);
                    Ok(Some(RgbaImage::from_pixel(
                        160,
                        90,
                        image::Rgba([count, 0, 0, 255]),
                    )))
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
                &stop,
                || Some((45, 70)),
                || {
                    thread::sleep(Duration::from_millis(400));
                    stop.store(true, Ordering::Release);
                    Ok(None)
                },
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
