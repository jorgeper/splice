use super::{Encoder, ffmpeg};
use crate::{error, recording};
use std::{
    io::{ErrorKind, Read},
    process::Command,
    sync::{atomic::Ordering, mpsc},
    thread,
    time::{Duration, Instant},
};
use tauri::{
    AppHandle, Manager, WebviewWindow,
    ipc::{Channel, Response},
};

#[tauri::command]
pub fn movie_test_stop(app: AppHandle) -> u64 {
    recording::store(&app)
        .preview
        .fetch_add(1, Ordering::SeqCst)
        + 1
}

#[tauri::command]
pub async fn find_playback(window: WebviewWindow, generation: u64) -> Result<Vec<String>, String> {
    if !matches!(window.label(), "capture" | recording::SOUND_TEST)
        || !window.is_visible().map_err(error)?
    {
        return Err("Find sound from the video recording controls.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let app = window.app_handle();
        super::system::playing(|| {
            recording::store(app).preview.load(Ordering::SeqCst) != generation
                || recording::capturing(app)
        })
    })
    .await
    .map_err(error)?
}

#[tauri::command]
pub async fn movie_test(
    window: WebviewWindow,
    generation: u64,
    id: String,
    camera: bool,
    system: bool,
    frames: Channel<Response>,
) -> Result<(), String> {
    let floating = window.label() == recording::SOUND_TEST && system && !camera;
    if !floating && (window.label() != "capture" || !window.is_visible().map_err(error)?) {
        return Err("Test inputs from the video recording controls.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let canceled = || {
            let app = window.app_handle();
            recording::store(app).preview.load(Ordering::SeqCst) != generation
                || recording::capturing(app)
        };
        if canceled() {
            return Ok(());
        }
        if system {
            let started = Instant::now();
            let finished =
                || canceled() || (!floating && started.elapsed() >= Duration::from_secs(10));
            return super::system::test(&id, finished, |level| {
                frames.send(Response::new(vec![level])).map_err(error)
            });
        }
        let mut cmd = ffmpeg();
        cmd.args(["-v", "error", "-nostdin"]);
        Encoder::device_input(&mut cmd, &id, camera)?;
        preview(cmd, camera, canceled, |data| {
            frames.send(Response::new(data)).map_err(error)
        })
    })
    .await
    .map_err(error)?
}

// A peak from -60 dBFS to full scale. Only the level, not the samples, reaches the UI.
pub(super) fn level(pcm: &[u8]) -> u8 {
    let peak = pcm
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs())
        .max()
        .unwrap_or(0);
    let db = 20. * (f32::from(peak) / 32768.).log10();
    ((db + 60.) * 100. / 60.).clamp(0., 100.) as u8
}

fn preview(
    mut cmd: Command,
    camera: bool,
    canceled: impl Fn() -> bool,
    send: impl Fn(Vec<u8>) -> Result<(), String>,
) -> Result<(), String> {
    cmd.args(["-t", "10"]);
    let bytes = if camera {
        cmd.args(["-an", "-vf", "fps=8,scale=320:180:force_original_aspect_ratio=decrease,pad=320:180:(ow-iw)/2:(oh-ih)/2", "-pix_fmt", "rgba", "-f", "rawvideo"]);
        320 * 180 * 4
    } else {
        cmd.args(["-vn", "-ac", "1", "-ar", "16000", "-f", "s16le"]);
        3200
    };
    let name = if camera { "webcam" } else { "microphone" };
    let mut encoder = Encoder::start(cmd.args(["-flush_packets", "1", "pipe:1"]), name)?;
    let mut stdout = encoder.child.stdout.take().ok_or("No device output.")?;
    // Keep Stop responsive even when the device is waiting for permission.
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        loop {
            let mut data = vec![0; bytes];
            if let Err(e) = stdout.read_exact(&mut data) {
                if e.kind() != ErrorKind::UnexpectedEof {
                    let _ = tx.send(Err(error(e)));
                }
                break;
            }
            let frame = if camera { data } else { vec![level(&data)] };
            if tx.send(Ok(frame)).is_err() {
                break;
            }
        }
    });
    let started = Instant::now();
    let mut received = false;
    while !canceled() {
        if started.elapsed() > Duration::from_secs(15) {
            return Err(format!(
                "The {name} timed out. Check permissions and close other apps using it."
            ));
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(frame) => {
                send(frame?)?;
                received = true;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                encoder.finish()?;
                return if received {
                    Ok(())
                } else {
                    Err(format!("No data from the {name}."))
                };
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn mic_meter_handles_silence_and_negative_peaks() {
        assert_eq!(level(&[0; 16]), 0);
        assert_eq!(level(&i16::MIN.to_le_bytes()), 100);
        assert!((48..=52).contains(&level(&1024_i16.to_le_bytes())));
    }

    #[test]
    #[ignore = "requires FFmpeg with lavfi"]
    fn preview_sends_rgba_or_levels_then_releases_the_input() {
        for (camera, fixture) in [
            (true, "color=red:size=640x480"),
            (false, "sine=frequency=440"),
        ] {
            let mut cmd = ffmpeg();
            cmd.args(["-v", "error", "-f", "lavfi", "-i", fixture]);
            let count = Cell::new(0);
            preview(
                cmd,
                camera,
                || count.get() >= 2,
                |data| {
                    if camera {
                        assert_eq!(data.len(), 320 * 180 * 4);
                        assert!(data[320 * 90 * 4 + 160 * 4] > 200);
                    } else {
                        assert_eq!(data.len(), 1);
                        assert!(data[0] > 0);
                    }
                    count.set(count.get() + 1);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(count.get(), 2);
        }
    }
}
