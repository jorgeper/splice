use super::{AUDIO, CAMERA, Clip, Project, SCREEN, SYSTEM, error, ffmpeg, unavailable};
use crate::recording::GIF_MAX_EDGE;
use std::{fs, path::Path, process::Stdio};

#[derive(Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Mp4,
    Webm,
    Gif,
    Master,
    Youtube(Preset),
}

#[derive(Clone, Copy, PartialEq, serde::Deserialize)]
pub struct Preset {
    pub short: bool,
    pub quality: u32,
    pub fill: bool,
    pub focus: u32,
    pub start: u32,
    pub end: u32,
}

impl Preset {
    fn bitrate(self, project: &Project) -> Result<u32, String> {
        let frames: u32 = project.edit.clips.iter().map(|c| c.end - c.start).sum();
        if self.start >= self.end || self.end > frames || self.focus > 100 {
            return Err("Check the YouTube range and crop position.".into());
        }
        if self.short && self.end - self.start > 180 * project.fps {
            return Err("Select up to three minutes for a Short.".into());
        }
        let (standard, high) = match self.quality {
            720 => (5000, 7500),
            1080 => (8000, 12000),
            1440 if !self.short => (16000, 24000),
            2160 if !self.short => (40000, 60000),
            _ => return Err("Unsupported YouTube resolution.".into()),
        };
        Ok(if project.fps > 30 { high } else { standard })
    }

    fn filter(self) -> String {
        let (w, h) = (self.quality * 16 / 9, self.quality);
        let (w, h) = if self.short { (h, w) } else { (w, h) };
        // Crop before upscaling to keep intermediate frames bounded even
        // when the user records a very wide strip of the screen.
        let frame = if self.fill {
            format!(
                "crop='max(2,min(iw,ih*{w}/{h}))':'max(2,min(ih,iw*{h}/{w}))':(iw-ow)*{0}/100:(ih-oh)*{0}/100,scale={w}:{h}:flags=lanczos",
                self.focus
            )
        } else {
            format!(
                "scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2:flags=lanczos,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2"
            )
        };
        format!(
            ",trim=start_frame={}:end_frame={},setpts=PTS-STARTPTS,{frame},setsar=1",
            self.start, self.end
        )
    }
}

impl Format {
    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Mp4 | Self::Master | Self::Youtube(_) => "mp4",
            Self::Webm => "webm",
            Self::Gif => "gif",
        }
    }
}

// Static marks use one transparent patch. Keyframed patches arrive as
// consecutive PNGs in a temporary file belonging to this project window.
#[derive(serde::Deserialize)]
pub struct Layer {
    pub x: u32,
    pub y: u32,
    pub png: Vec<u8>,
}

// Make one continuous pass over the originals, even for a heavily cut timeline.
fn ranges(clips: &[Clip], include: impl Fn(&Clip) -> bool) -> String {
    clips
        .iter()
        .filter(|clip| include(clip))
        .map(|c| format!("between(n,{},{})", c.start, c.end - 1))
        .collect::<Vec<_>>()
        .join("+")
}

fn graph(
    project: &Project,
    camera: bool,
    sound: &[&str],
    format: Format,
    layers: &[Layer],
) -> String {
    let fps = project.fps;
    let edit = &project.edit;
    let keep = ranges(&edit.clips, |_| true);
    let mut graph = String::new();
    let mut video = "[0:v]";
    if camera {
        let c = &edit.crop;
        let left = 640 * c.left / 100;
        let top = 360 * c.top / 100;
        let cw = 640 * c.right / 100 - left;
        let ch = 360 * c.bottom / 100 - top;
        let base = project.width.min(project.height * 16 / 9) * edit.size / 100;
        let width = (base * cw / 640 / 2 * 2).max(2);
        let height = (base * ch / 640 / 2 * 2).max(2);
        let visible = ranges(&edit.clips, |c| !c.hidden);
        graph.push_str(&format!(
            "[1:v]crop={cw}:{ch}:{left}:{top}:exact=1,scale={width}:{height},setsar=1[cam];[0:v][cam]overlay=x=(W-w)*{}/100:y=(H-h)*{}/100:eof_action=pass:enable='{visible}'[video];",
            edit.x, edit.y
        ));
        video = "[video]";
    }
    graph.push_str(&format!("{video}select='{keep}',settb=1/{fps},setpts=N"));
    for (i, (mark, layer)) in edit.output_marks().zip(layers).enumerate() {
        let input = 1 + usize::from(camera) + sound.len() + i;
        let start = mark.start;
        let end = mark.end - 1;
        let fade = 4.min((end - start) / 2);
        graph.push_str(&format!("[base{i}];[{input}:v]format=rgba,"));
        if mark.fade && fade > 0 {
            graph.push_str(&format!(
                "fade=in:0:{fade}:alpha=1,fade=out:{}:{fade}:alpha=1,",
                end + 1 - start - fade
            ));
        }
        graph.push_str(&format!(
            "setpts=PTS+{start}[mark{i}];[base{i}][mark{i}]overlay={}:{}:eof_action=pass:enable='between(n,{start},{end})'",
            layer.x, layer.y
        ));
    }
    if let Some(r) = edit.frame_crop {
        graph.push_str(&format!(",crop={}:{}:{}:{}", r.width, r.height, r.x, r.y));
    }
    super::effects::append(&mut graph, project);
    if let Format::Youtube(p) = format {
        graph.push_str(&p.filter());
    }
    if format == Format::Gif {
        // A GIF times its frames in hundredths of a second, and browsers show
        // a frame of one hundredth for a tenth of a second. At 60 frames a
        // second every third frame is that short: the GIF played about three
        // times too slow. Every other frame is kept instead.
        if project.fps > 50 {
            graph.push_str(&format!(",fps={}", project.fps / 2));
        }
        // Per-frame palettes avoid buffering the entire edited recording for a global palette.
        graph.push_str(&format!(
            ",scale='min(iw,{GIF_MAX_EDGE})':'min(ih,{GIF_MAX_EDGE})':force_original_aspect_ratio=decrease:flags=lanczos,\
             setsar=1,format=bgra,split[frames][colors];[colors]palettegen=stats_mode=single[palette];\
             [frames][palette]paletteuse=new=1:dither=bayer"
        ));
    }
    graph.push_str("[out]");
    if format == Format::Gif {
        return graph;
    }
    let inputs = sound.len() + edit.sounds.len();
    let samples = u64::from(48000 / fps);
    let total: u64 = edit
        .clips
        .iter()
        .map(|c| u64::from(c.end - c.start) * samples)
        .sum();
    for (i, name) in sound.iter().enumerate() {
        let input = 1 + usize::from(camera) + i;
        // One audio block per screen frame prevents drift across cuts.
        graph.push_str(&format!(
            ";[{input}:a]aresample=48000,apad=whole_len={},asetnsamples=n={}",
            u64::from(project.frames) * u64::from(48000 / fps),
            48000 / fps
        ));
        let gain = if *name == SYSTEM {
            edit.system_gain
        } else {
            edit.mic_gain
        };
        graph.push_str(&format!(",volume={}", gain as f64 / 100.));
        if inputs > 1 {
            graph.push_str(",aformat=channel_layouts=stereo");
        }
        let silence = ranges(&edit.clips, |c| {
            if *name == SYSTEM {
                c.system_muted
            } else {
                c.muted
            }
        });
        if !silence.is_empty() {
            graph.push_str(&format!(",volume=0:enable='{silence}'"));
        }
        graph.push_str(&format!(",aselect='{keep}'"));
        graph.push_str(&format!(",asetpts=N/SR/TB[sound{i}]"));
    }
    for (i, cue) in edit.sounds.iter().enumerate() {
        let input = 1 + usize::from(camera) + sound.len() + layers.len() + i;
        let index = sound.len() + i;
        let start = u64::from(cue.start) * samples;
        let length = u64::from(cue.end - cue.start) * samples;
        let gain = cue.amount as f64 / 100.;
        graph.push_str(&format!(";[{input}:a]aresample=48000,aformat=channel_layouts=stereo,atrim=end_sample={length},volume={gain},adelay={start}S:all=1,apad=whole_len={total}[sound{index}]"));
    }
    if inputs > 0 {
        graph.push(';');
        for i in 0..inputs {
            graph.push_str(&format!("[sound{i}]"));
        }
        if inputs > 1 {
            graph.push_str(&format!("amix=inputs={inputs}:normalize=0,"));
        }
        if let Format::Youtube(p) = format {
            graph.push_str(&format!(
                "atrim=start_sample={}:end_sample={},asetpts=N/SR/TB,",
                u64::from(p.start) * samples,
                u64::from(p.end) * samples
            ));
        }
        graph.push_str("alimiter=limit=0.95:level=0:latency=1[sound]");
    }
    graph
}

pub(super) fn render(
    project: &Project,
    path: &Path,
    destination: &Path,
    format: Format,
    layers: &[Layer],
    assets: Option<&Path>,
) -> Result<(), String> {
    if layers.len() != project.edit.output_marks().count() {
        return Err("The annotation track changed. Please export again.".into());
    }
    let bitrate = match format {
        Format::Youtube(p) => p.bitrate(project)?,
        _ => 0,
    };
    let camera = project.camera && project.edit.clips.iter().any(|c| !c.hidden);
    let mut sound = Vec::new();
    if format != Format::Gif {
        if project.has(AUDIO) && project.edit.clips.iter().any(|c| !c.muted) {
            sound.push(AUDIO);
        }
        if project.has(SYSTEM) && project.edit.clips.iter().any(|c| !c.system_muted) {
            sound.push(SYSTEM);
        }
    }
    if destination.exists() {
        let existing = destination.canonicalize().map_err(error)?;
        let replacement = existing.parent() == path.parent()
            && existing
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("splice-") && super::media::base_name(n).is_some());
        if replacement
            || project.sources().any(|name| {
                path.with_file_name(name).canonicalize().as_ref().ok() == Some(&existing)
            })
        {
            return Err("Choose a new file. Export cannot replace a source recording.".into());
        }
    }
    let folder = destination.parent().ok_or("Choose an export folder.")?;
    let tmp = tempfile::Builder::new()
        .suffix(&format!(".{}", format.extension()))
        .tempfile_in(folder)
        .map_err(error)?
        .into_temp_path();
    let mut command = ffmpeg();
    command.args(["-v", "error", "-nostdin", "-y"]);
    for track in [Some(SCREEN), camera.then_some(CAMERA)]
        .into_iter()
        .flatten()
        .chain(sound.iter().copied())
    {
        command
            .args(["-protocol_whitelist", "file", "-f", "mov", "-i"])
            .arg(path.with_file_name(project.source(track)));
    }
    let images = tempfile::tempdir().map_err(error)?;
    let asset = |slot: usize| {
        assets
            .map(|p| p.join(slot.to_string()))
            .filter(|p| p.is_file())
            .ok_or("Missing effect data. Please export again.")
    };
    for (i, (mark, layer)) in project.edit.output_marks().zip(layers).enumerate() {
        if !mark.keys.is_empty() {
            command
                .args([
                    "-f",
                    "image2pipe",
                    "-framerate",
                    &project.fps.to_string(),
                    "-c:v",
                    "png",
                    "-i",
                ])
                .arg(asset(i)?);
            continue;
        }
        if layer.x >= project.width
            || layer.y >= project.height
            || !layer.png.starts_with(b"\x89PNG\r\n\x1a\n")
        {
            return Err("Invalid annotation image.".into());
        }
        let png = images.path().join(format!("mark{i}.png"));
        fs::write(&png, &layer.png).map_err(error)?;
        let duration = f64::from(mark.end - mark.start) / f64::from(project.fps);
        command
            .args([
                "-f",
                "image2",
                "-pattern_type",
                "none",
                "-loop",
                "1",
                "-framerate",
                &project.fps.to_string(),
                "-t",
                &duration.to_string(),
                "-i",
            ])
            .arg(png);
    }
    if format != Format::Gif {
        for i in 0..project.edit.sounds.len() {
            command
                .args(["-f", "f32le", "-ar", "24000", "-ac", "1", "-i"])
                .arg(asset(32 + i)?);
        }
    }
    // Cursor automation and many cuts can exceed the Windows command-line limit.
    let script = images.path().join("filters.txt");
    fs::write(&script, graph(project, camera, &sound, format, layers)).map_err(error)?;
    command
        .arg("-filter_complex_script")
        .arg(script)
        .args(["-map", "[out]"]);
    let has_sound = format != Format::Gif && (!sound.is_empty() || !project.edit.sounds.is_empty());
    if has_sound {
        command.args([
            "-map",
            "[sound]",
            "-c:a",
            if format == Format::Webm {
                "libopus"
            } else {
                "aac"
            },
        ]);
    }
    match format {
        // Equal palette indices can mean different colors on successive frames.
        Format::Gif => command.args(["-c:v", "gif", "-gifflags", "0", "-loop", "0"]),
        Format::Webm => command.args([
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuv420p",
            "-row-mt",
            "1",
            "-cpu-used",
            "4",
            "-crf",
            "30",
            "-b:v",
            "0",
        ]),
        Format::Youtube(_) => {
            if has_sound {
                command.args(["-ar", "48000", "-ac", "2", "-b:a", "384k"]);
            }
            command.args([
                "-c:v",
                "libx264",
                "-profile:v",
                "high",
                "-pix_fmt",
                "yuv420p",
                "-preset",
                "fast",
                "-bf",
                "2",
                "-g",
                &(project.fps / 2).to_string(),
                "-b:v",
                &format!("{bitrate}k"),
                "-movflags",
                "+faststart",
            ])
        }
        Format::Mp4 | Format::Master => command.args([
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-preset",
            "veryfast",
            "-crf",
            if format == Format::Master { "15" } else { "19" },
            "-movflags",
            "+faststart",
        ]),
    };
    let output = command
        .arg(&tmp)
        .stdin(Stdio::null())
        .output()
        .map_err(unavailable)?;
    if !output.status.success() || fs::metadata(&tmp).map_err(error)?.len() == 0 {
        return Err(format!(
            "Export failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    place(tmp, destination)
}

/// Moves a finished export to where the person asked for it. On Windows a
/// file that a player has open cannot be replaced, which is only known now,
/// after the whole encode. The export is then kept under the next free name
/// beside it, where it was thrown away.
pub(super) fn place(tmp: tempfile::TempPath, destination: &Path) -> Result<(), String> {
    let Err(refused) = tmp.persist(destination) else {
        return Ok(());
    };
    let reason = error(&refused.error);
    let (Some(folder), Some(name)) = (
        destination.parent(),
        destination.file_name().and_then(|name| name.to_str()),
    ) else {
        return Err(reason);
    };
    let other = crate::settings::unused_path(folder, name);
    refused.path.persist(&other).map_err(|_| reason.clone())?;
    Err(format!(
        "{name} could not be replaced ({reason}). It may be open in another app. The export is saved as {}.",
        other.file_name().unwrap_or_default().to_string_lossy()
    ))
}
