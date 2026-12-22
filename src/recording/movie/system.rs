//! Selected playback loopback or audio mix. Keep encoding and pipe writes off the audio thread.
use super::{Encoder, encoder, error};
use crate::project::SYSTEM;
use cpal::{
    SampleFormat,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub(super) struct Playback {
    stream: cpal::Stream,
    worker: thread::JoinHandle<Result<(), String>>,
    sender: mpsc::SyncSender<Packet>,
    start: Instant,
}

enum Packet {
    Audio(Duration, Vec<u8>),
    Error(String),
    Stop(Duration),
}

// Bind the device shown in the picker by ID. In particular, a changed
// default or a disconnected interface must not silently switch recordings.
pub(super) fn devices() -> Result<Vec<(String, String)>, String> {
    let host = cpal::default_host();
    let default = host.default_output_device().and_then(|d| d.id().ok());
    let mut devices = Vec::new();
    for device in host.devices().map_err(error)? {
        let (Ok(id), Ok(desc)) = (device.id(), device.description()) else {
            continue;
        };
        let name = desc.name();
        if can_loopback(&device) {
            let entry = (format!("output:{id}"), name.to_owned());
            if default.as_ref() == Some(&id) {
                devices.insert(0, (entry.0, format!("Default · {name}")));
            } else {
                devices.push(entry);
            }
        }
        if device.supports_input() {
            devices.push((format!("input:{id}"), name.to_owned()));
        }
    }
    Ok(devices)
}

fn can_loopback(device: &cpal::Device) -> bool {
    // CPAL uses the microphone side of duplex devices on macOS.
    device.supports_output() && !(cfg!(target_os = "macos") && device.supports_input())
}

struct Source {
    device: cpal::Device,
    config: cpal::SupportedStreamConfig,
    raw: &'static str,
}

impl Source {
    fn open(selection: &str) -> Result<Self, String> {
        let (kind, id) = selection
            .split_once(':')
            .ok_or("Choose a computer audio device.")?;
        let id = id.parse().map_err(error)?;
        let device = cpal::default_host().device_by_id(&id).ok_or(
            "Computer audio device disconnected. Reopen the recorder and choose another device.",
        )?;
        let config = match kind {
            "output" if can_loopback(&device) => device.default_output_config(),
            "input" if device.supports_input() => device.default_input_config(),
            _ => return Err("Unavailable computer audio source. Choose another device.".into()),
        }
        .map_err(error)?;
        let raw = match config.sample_format() {
            SampleFormat::F32 => "f32le",
            SampleFormat::I16 => "s16le",
            SampleFormat::I32 => "s32le",
            format => return Err(format!("Unsupported sample format: {format}")),
        };
        Ok(Self {
            device,
            config,
            raw,
        })
    }

    fn listen(
        &self,
        level: Arc<AtomicU8>,
        mut receive: impl FnMut(&[u8]) + Send + 'static,
        mut failed: impl FnMut(cpal::Error) + Send + 'static,
    ) -> Result<cpal::Stream, String> {
        let stream = self
            .device
            .build_input_stream_raw(
                self.config.config(),
                self.config.sample_format(),
                move |data, _| {
                    level.fetch_max(peak(data), Ordering::Relaxed);
                    receive(data.bytes());
                },
                move |e| {
                    // WASAPI reports discontinuities when some virtual devices
                    // start. The stream continues delivering usable packets.
                    if e.kind() != cpal::ErrorKind::Xrun {
                        failed(e);
                    }
                },
                None,
            )
            .map_err(error)?;
        stream.play().map_err(error)?;
        Ok(stream)
    }
}

// Read every channel. Averaging first can hide stereo signals in opposite phase.
fn peak(data: &cpal::Data) -> u8 {
    let amplitude = match data.sample_format() {
        SampleFormat::F32 => data
            .as_slice::<f32>()
            .unwrap()
            .iter()
            .fold(0f32, |m, s| m.max(s.abs())),
        SampleFormat::I16 => {
            data.as_slice::<i16>()
                .unwrap()
                .iter()
                .map(|s| s.unsigned_abs())
                .max()
                .unwrap_or(0) as f32
                / 32768.
        }
        SampleFormat::I32 => {
            data.as_slice::<i32>()
                .unwrap()
                .iter()
                .map(|s| s.unsigned_abs())
                .max()
                .unwrap_or(0) as f32
                / 2147483648.
        }
        _ => 0.,
    };
    // Ignore the steady noise floor of otherwise idle playback devices.
    let level = ((20. * amplitude.log10() + 60.) * 100. / 60.).clamp(0., 100.) as u8;
    if level <= 6 { 0 } else { level }
}

// Some virtual outputs share a driver that allows only one loopback at
// a time. Release each probe before checking the next. Never open inputs.
pub(super) fn playing(canceled: impl Fn() -> bool) -> Result<Vec<String>, String> {
    let mut found = vec![];
    for (id, _) in devices()? {
        if canceled() {
            return Ok(vec![]);
        }
        if !id.starts_with("output:") {
            continue;
        }
        let Ok(source) = Source::open(&id) else {
            continue;
        };
        let level = Arc::new(AtomicU8::new(0));
        let Ok(_stream) = source.listen(level.clone(), |_| {}, |_| {}) else {
            continue;
        };
        let mut peaks = [0; 5];
        for peak in &mut peaks {
            if canceled() {
                return Ok(vec![]);
            }
            thread::sleep(Duration::from_millis(90));
            *peak = level.swap(0, Ordering::Relaxed);
        }
        // Virtual cables can briefly replay old samples at startup. Prefer
        // sustained sound over a loud transient or a notification.
        peaks.sort_unstable();
        if peaks[2] > 0 {
            found.push((id, peaks[2]));
        }
    }
    found.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
    Ok(found.into_iter().map(|(id, _)| id).collect())
}

pub(super) fn test(
    selection: &str,
    canceled: impl Fn() -> bool,
    send: impl Fn(u8) -> Result<(), String>,
) -> Result<(), String> {
    let source = Source::open(selection)?;
    let level = Arc::new(AtomicU8::new(0));
    let (tx, rx) = mpsc::sync_channel(1);
    let _stream = source.listen(
        level.clone(),
        |_| {},
        move |e| {
            let _ = tx.try_send(error(e));
        },
    )?;
    let start = Instant::now();
    while !canceled() && start.elapsed() < Duration::from_secs(10) {
        match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(e) => return Err(e),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("Computer audio stopped.".into());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => send(level.swap(0, Ordering::Relaxed))?,
        }
    }
    Ok(())
}

impl Playback {
    pub(super) fn start(
        folder: &Path,
        start: Instant,
        selection: &str,
        level: Arc<AtomicU8>,
    ) -> Result<Self, String> {
        let source = Source::open(selection)?;
        let rate = source.config.sample_rate();
        let channels = source.config.channels();
        let stride = source.config.sample_format().sample_size() * usize::from(channels);
        let (sender, receiver) = mpsc::sync_channel(128);
        let audio = sender.clone();
        let errors = sender.clone();
        let stream = source.listen(
            level,
            move |data| {
                let _ = audio.try_send(Packet::Audio(start.elapsed(), data.to_vec()));
            },
            move |e| {
                let _ = errors.try_send(Packet::Error(error(e)));
            },
        )?;
        let mut cmd = encoder();
        cmd.args([
            "-f",
            source.raw,
            "-ar",
            &rate.to_string(),
            "-ac",
            &channels.to_string(),
            "-i",
            "pipe:0",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-c:a",
            "aac",
            "-b:a",
            "256k",
        ])
        .arg(folder.join(SYSTEM));
        let mut encoder = Encoder::start(&mut cmd, SYSTEM)?;
        let worker = thread::Builder::new()
            .spawn(move || {
                write_pcm(receiver, rate, stride, |data| encoder.write(data))?;
                encoder.child.stdin.take();
                encoder.finish()
            })
            .map_err(error)?;
        Ok(Self {
            stream,
            worker,
            sender,
            start,
        })
    }

    pub(super) fn finish(self) -> Result<(), String> {
        let end = self.start.elapsed();
        drop(self.stream);
        let _ = self.sender.send(Packet::Stop(end));
        self.worker
            .join()
            .map_err(|_| "Computer audio worker stopped.")?
    }
}

// WASAPI can stop delivering packets during silence. Fill gaps against
// the screen clock, tolerating normal callback jitter between packets.
fn write_pcm(
    receiver: mpsc::Receiver<Packet>,
    rate: u32,
    stride: usize,
    mut write: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut written = 0u64;
    let zeros = vec![0u8; 4096 * stride];
    for packet in receiver {
        let (time, samples) = match packet {
            Packet::Audio(time, bytes) => (time, Some(bytes)),
            Packet::Error(e) => return Err(e),
            Packet::Stop(time) => (time, None),
        };
        let end = (time.as_secs_f64() * f64::from(rate)).round() as u64;
        let count = samples.as_ref().map_or(0, |b| b.len() / stride) as u64;
        let mut gap = end.saturating_sub(written + count);
        if written == 0 || samples.is_none() || gap > u64::from(rate) / 20 {
            while gap > 0 {
                let n = gap.min(4096);
                write(&zeros[..n as usize * stride])?;
                gap -= n;
                written += n;
            }
        }
        let Some(samples) = samples else { break };
        write(&samples)?;
        written += count;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_intervals_stay_in_sync() {
        let (tx, rx) = mpsc::sync_channel(3);
        tx.send(Packet::Audio(Duration::from_millis(100), vec![1; 20]))
            .unwrap();
        tx.send(Packet::Audio(Duration::from_millis(900), vec![2; 20]))
            .unwrap();
        tx.send(Packet::Stop(Duration::from_secs(1))).unwrap();
        let mut output = vec![];
        write_pcm(rx, 1000, 2, |b| {
            output.extend_from_slice(b);
            Ok(())
        })
        .unwrap();
        assert_eq!(output.len(), 2000);
        assert_eq!(&output[180..200], &[1; 20]);
        assert_eq!(&output[1780..1800], &[2; 20]);
        assert!(output[200..1780].iter().all(|v| *v == 0));
    }
}
