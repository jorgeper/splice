use super::{AUDIO, CAMERA, Clip, Project, SCREEN, SYSTEM, error, ffmpeg, unavailable};
use crate::recording::GIF_MAX_EDGE;
use std::{fs, path::Path, process::Stdio};

#[derive(Clone, Copy, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Mp4,
    Webm,
    Gif,
}

impl Format {
    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Webm => "webm",
            Self::Gif => "gif",
        }
    }
}

// The webview rasterizes each mark once with exactly the same brush and font
// as the preview. Only these small transparent patches are needed at export.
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
    for (i, (mark, layer)) in edit.annotations.iter().zip(layers).enumerate() {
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
    if format == Format::Gif {
        // Per-frame palettes avoid buffering the entire edited recording for a global palette.
        graph.push_str(&format!(
            ",scale='min(iw,{GIF_MAX_EDGE})':'min(ih,{GIF_MAX_EDGE})':force_original_aspect_ratio=decrease:flags=lanczos,\
             setsar=1,format=bgra,split[frames][colors];[colors]palettegen=stats_mode=single[palette];\
             [frames][palette]paletteuse=new=1:dither=bayer"
        ));
    }
    graph.push_str("[out]");
    for (i, name) in sound.iter().enumerate() {
        let input = 1 + usize::from(camera) + i;
        // One audio block per screen frame prevents drift across cuts.
        graph.push_str(&format!(
            ";[{input}:a]aresample=48000,apad=whole_len={},asetnsamples=n={}",
            u64::from(project.frames) * u64::from(48000 / fps),
            48000 / fps
        ));
        if sound.len() == 2 {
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
        graph.push_str(&format!(",aselect='{keep}',asetpts=N/SR/TB[sound{i}]"));
    }
    if sound.len() == 2 {
        graph.push_str(
            ";[sound0][sound1]amix=inputs=2:normalize=0,alimiter=limit=0.95:latency=1[sound]",
        );
    }
    graph
}

pub(super) fn render(
    project: &Project,
    path: &Path,
    destination: &Path,
    format: Format,
    layers: &[Layer],
) -> Result<(), String> {
    if layers.len() != project.edit.annotations.len() {
        return Err("The annotation track changed. Please export again.".into());
    }
    let camera = project.camera && project.edit.clips.iter().any(|c| !c.hidden);
    let mut sound = Vec::new();
    if format != Format::Gif {
        if project.audio && project.edit.clips.iter().any(|c| !c.muted) {
            sound.push(AUDIO);
        }
        if project.system && project.edit.clips.iter().any(|c| !c.system_muted) {
            sound.push(SYSTEM);
        }
    }
    if destination.exists() {
        let existing = destination.canonicalize().map_err(error)?;
        if project
            .tracks()
            .any(|name| path.with_file_name(name).canonicalize().as_ref().ok() == Some(&existing))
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
            .arg(path.with_file_name(track));
    }
    let images = tempfile::tempdir().map_err(error)?;
    for (i, (mark, layer)) in project.edit.annotations.iter().zip(layers).enumerate() {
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
    command
        .arg("-filter_complex")
        .arg(graph(project, camera, &sound, format, layers))
        .args(["-map", "[out]"]);
    if !sound.is_empty() {
        command.args([
            "-map",
            if sound.len() == 1 {
                "[sound0]"
            } else {
                "[sound]"
            },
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
        Format::Mp4 => command.args([
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-preset",
            "veryfast",
            "-crf",
            "19",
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
    tmp.persist(destination).map_err(error)?;
    Ok(())
}
