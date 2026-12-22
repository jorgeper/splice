//! Default playback device loopback. Keep encoding and pipe writes off the audio thread.
use super::{Encoder, encoder, error};
use crate::project::SYSTEM;
use cpal::{
    SampleFormat,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    path::Path,
    sync::mpsc,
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

impl Playback {
    pub(super) fn start(folder: &Path, start: Instant) -> Result<Self, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("No default computer audio output.")?;
        // Core Audio uses a process tap only for output-only devices. Never
        // silently record the input side of a duplex device.
        #[cfg(target_os = "macos")]
        if device.supports_input() {
            return Err("Choose an output-only playback device for computer audio.".into());
        }
        let config = device.default_output_config().map_err(error)?;
        let format = config.sample_format();
        let raw = match format {
            SampleFormat::F32 => "f32le",
            SampleFormat::I16 => "s16le",
            SampleFormat::I32 => "s32le",
            _ => return Err(format!("Unsupported playback sample format: {format}")),
        };
        let rate = config.sample_rate();
        let channels = config.channels();
        let stride = format.sample_size() * usize::from(channels);
        let (sender, receiver) = mpsc::sync_channel(128);
        let audio = sender.clone();
        let errors = sender.clone();
        let stream = device
            .build_input_stream_raw(
                config.into(),
                format,
                move |data, _| {
                    let _ = audio.try_send(Packet::Audio(start.elapsed(), data.bytes().to_vec()));
                },
                move |e| {
                    let _ = errors.try_send(Packet::Error(error(e)));
                },
                None,
            )
            .map_err(error)?;
        let mut cmd = encoder();
        cmd.args([
            "-f",
            raw,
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
        stream.play().map_err(error)?;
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
