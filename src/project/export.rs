use super::{AUDIO, CAMERA, Clip, FPS, Project, SCREEN, error, ffmpeg, unavailable};
use std::{fs, path::Path, process::Stdio};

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

fn graph(project: &Project, camera: bool, audio: bool, layers: &[Layer]) -> String {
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
    graph.push_str(&format!("{video}select='{keep}',settb=1/{FPS},setpts=N"));
    for (i, (mark, layer)) in edit.annotations.iter().zip(layers).enumerate() {
        let input = 1 + usize::from(camera) + usize::from(audio) + i;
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
    graph.push_str("[out]");
    if audio {
        let input = if camera { 2 } else { 1 };
        // Exactly one audio block per screen frame. Cutting by AAC packet
        // boundaries instead would accumulate drift after repeated edits.
        graph.push_str(&format!(
            ";[{input}:a]aresample=48000,apad=whole_len={},asetnsamples=n={}",
            u64::from(project.frames) * u64::from(48000 / FPS),
            48000 / FPS
        ));
        let silence = ranges(&edit.clips, |c| c.muted);
        if !silence.is_empty() {
            graph.push_str(&format!(",volume=0:enable='{silence}'"));
        }
        graph.push_str(&format!(",aselect='{keep}',asetpts=N/SR/TB[sound]"));
    }
    graph
}

pub(super) fn render(
    project: &Project,
    path: &Path,
    destination: &Path,
    webm: bool,
    layers: &[Layer],
) -> Result<(), String> {
    if layers.len() != project.edit.annotations.len() {
        return Err("The annotation track changed. Please export again.".into());
    }
    let camera = project.camera && project.edit.clips.iter().any(|c| !c.hidden);
    let audio = project.audio && project.edit.clips.iter().any(|c| !c.muted);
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
        .suffix(if webm { ".webm" } else { ".mp4" })
        .tempfile_in(folder)
        .map_err(error)?
        .into_temp_path();
    let mut command = ffmpeg();
    command.args(["-v", "error", "-nostdin", "-y"]);
    for track in [
        Some(SCREEN),
        camera.then_some(CAMERA),
        audio.then_some(AUDIO),
    ]
    .into_iter()
    .flatten()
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
        let duration = f64::from(mark.end - mark.start) / f64::from(FPS);
        command
            .args([
                "-f",
                "image2",
                "-pattern_type",
                "none",
                "-loop",
                "1",
                "-framerate",
                &FPS.to_string(),
                "-t",
                &duration.to_string(),
                "-i",
            ])
            .arg(png);
    }
    command
        .arg("-filter_complex")
        .arg(graph(project, camera, audio, layers))
        .args(["-map", "[out]"]);
    if audio {
        command.args([
            "-map",
            "[sound]",
            "-c:a",
            if webm { "libopus" } else { "aac" },
        ]);
    }
    if webm {
        command.args([
            "-c:v",
            "libvpx-vp9",
            "-row-mt",
            "1",
            "-cpu-used",
            "4",
            "-crf",
            "30",
            "-b:v",
            "0",
        ]);
    } else {
        command.args([
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "19",
            "-movflags",
            "+faststart",
        ]);
    }
    let output = command
        .args(["-pix_fmt", "yuv420p"])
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
