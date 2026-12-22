use super::{AUDIO, CAMERA, Project, SCREEN, SYSTEM, ffmpeg, unavailable};
use std::path::Path;

// One bounded image per source. The editor samples these again after cuts,
// undo and resizes without decoding the recording a second time.
pub(super) fn render(project: &Project, path: &Path, track: &str) -> Result<Vec<u8>, String> {
    let (name, filter) = match track {
        "audio" | "system"
            if (track == "audio" && project.has(AUDIO))
                || (track == "system" && project.has(SYSTEM)) =>
        {
            let samples = u64::from(project.frames) * u64::from(48000 / project.fps);
            (
                if track == "audio" { AUDIO } else { SYSTEM },
                format!(
                    "aresample=48000,aformat=channel_layouts=mono,apad=whole_len={samples},atrim=end_sample={samples},showwavespic=s=2048x64:colors=0x88f4cf:scale=sqrt:filter=peak"
                ),
            )
        }
        "screen" | "camera" if track == "screen" || project.camera => {
            let name = if track == "screen" { SCREEN } else { CAMERA };
            let stride = project.frames.div_ceil(96);
            (
                name,
                format!(
                    "select=not(mod(n\\,{stride})),scale=96:54:force_original_aspect_ratio=increase,crop=96:54,setsar=1,tile=12x8"
                ),
            )
        }
        _ => return Err("This video track is not available.".into()),
    };
    let result = ffmpeg()
        .args([
            "-v",
            "error",
            "-nostdin",
            "-threads",
            "2",
            "-protocol_whitelist",
            "file",
            "-f",
            "mov",
            "-i",
        ])
        .arg(path.with_file_name(project.source(name)))
        .args([
            "-filter_complex",
            &filter,
            "-frames:v",
            "1",
            "-c:v",
            "png",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .output()
        .map_err(unavailable)?;
    if !result.status.success() || result.stdout.is_empty() {
        return Err(format!(
            "Could not draw the {track} track. {}",
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    Ok(result.stdout)
}
