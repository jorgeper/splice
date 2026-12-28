//! A share owns one temporary checkout. The caller selects tracks, never
//! paths. Imported files are project-owned copies and history stores only names.
use super::{AUDIO, CAMERA, Project, SCREEN, SYSTEM, error, media_command, path};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, sync::Mutex};
use tauri::WebviewWindow;
use tempfile::{TempDir, TempPath};

pub(super) type Versions = BTreeMap<String, String>;

fn track(name: &str) -> Result<&'static str, String> {
    match name {
        "screen" => Ok(SCREEN),
        "camera" => Ok(CAMERA),
        "audio" => Ok(AUDIO),
        "system" => Ok(SYSTEM),
        _ => Err("Unknown media track.".into()),
    }
}

// Only a fixed recording name or splice-<random id>-<recording> may be
// streamed. Never join an unchecked string from an editable project file.
pub(super) fn base_name(name: &str) -> Option<&str> {
    let base = if let Some(rest) = name.strip_prefix("splice-") {
        let (id, base) = rest.split_once('-')?;
        if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        base
    } else {
        name
    };
    matches!(base, SCREEN | CAMERA | AUDIO | SYSTEM).then_some(base)
}

impl Project {
    pub(super) fn has(&self, name: &str) -> bool {
        self.tracks().any(|t| t == name) || self.edit.media.contains_key(name)
    }

    pub(super) fn source<'a>(&'a self, name: &'a str) -> &'a str {
        self.edit
            .media
            .get(name)
            .map(String::as_str)
            .unwrap_or(name)
    }

    pub(super) fn sources(&self) -> impl Iterator<Item = &str> {
        self.tracks()
            .chain(self.edit.media.values().map(String::as_str))
    }

    pub(super) fn validate_media(&self) -> Result<(), String> {
        for (name, file) in &self.edit.media {
            if file == name || base_name(file) != Some(name) || (name == CAMERA && !self.camera) {
                return Err("Invalid replacement track.".into());
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub enum Operation {
    Checkout { tracks: Vec<String>, original: bool },
    Apply { checkout: String },
    Commit { checkout: String },
    Discard { checkout: String },
}

struct Checkout {
    dir: TempDir,
    id: String,
    tracks: Vec<&'static str>,
    base: Versions,
    staged: Vec<TempPath>,
}

#[derive(Default)]
pub struct Workspace(Mutex<Option<Checkout>>);

impl Workspace {
    fn run(&self, path: &Path, op: Operation) -> Result<Value, String> {
        let mut slot = self
            .0
            .try_lock()
            .map_err(|_| "Media operation already running.")?;
        if let Operation::Checkout { tracks, original } = op {
            if slot.is_some() {
                return Err("Apply or discard the current checkout first.".into());
            }
            let project = Project::load(path)?;
            let (checkout, info) = Checkout::create(&project, path, tracks, original)?;
            *slot = Some(checkout);
            return Ok(info);
        }
        let current = slot.as_mut().ok_or("No active checkout.")?;
        let checkout = match &op {
            Operation::Apply { checkout }
            | Operation::Commit { checkout }
            | Operation::Discard { checkout } => checkout,
            Operation::Checkout { .. } => unreachable!(),
        };
        if *checkout != current.id {
            return Err("Checkout no longer active.".into());
        }
        if matches!(op, Operation::Apply { .. }) {
            let project = Project::load(path)?;
            return Ok(json!({"media":current.prepare(&project,path)?}));
        }
        if matches!(op, Operation::Commit { .. }) {
            if current.staged.len() != current.tracks.len() {
                return Err("Validate all outputs before importing.".into());
            }
            for file in current.staged.drain(..) {
                file.keep().map_err(error)?;
            }
        }
        *slot = None;
        Ok(json!({}))
    }
}

#[tauri::command]
pub async fn project_media(window: WebviewWindow, operation: Operation) -> Result<Value, String> {
    let workspace = crate::agent::workspace(&window)?;
    let project = path(&window)?;
    tauri::async_runtime::spawn_blocking(move || workspace.run(&project, operation))
        .await
        .map_err(error)?
}

impl Checkout {
    fn create(
        project: &Project,
        path: &Path,
        requested: Vec<String>,
        original: bool,
    ) -> Result<(Self, Value), String> {
        if !(1..=4).contains(&requested.len()) {
            return Err("Choose one to four tracks.".into());
        }
        let dir = tempfile::Builder::new()
            .prefix("splice-media-")
            .rand_bytes(16)
            .tempdir()
            .map_err(error)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).map_err(error)?;
        }
        let id = dir
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let mut tracks = Vec::new();
        let mut files = json!({});
        for key in requested {
            let name = track(&key)?;
            if tracks.contains(&name) || (name == CAMERA && !project.camera) {
                return Err("Duplicate or unavailable track.".into());
            }
            let input = if original { name } else { project.source(name) };
            let copy = if input != name || project.tracks().any(|t| t == name) {
                let file = dir.path().join(name);
                fs::copy(path.with_file_name(input), &file).map_err(error)?;
                Some(file)
            } else {
                // A silent recording may acquire a soundtrack.
                None
            };
            files[key] = json!({"input":copy,"output":dir.path().join(format!("out-{name}"))});
            tracks.push(name);
        }
        let manifest = dir.path().join("media.json");
        let info = json!({"checkout":id,"manifest":manifest,"tracks":files,"fps":project.fps,
            "frames":project.frames,"width":project.width,"height":project.height});
        fs::write(manifest, info.to_string()).map_err(error)?;
        Ok((
            Self {
                dir,
                id,
                tracks,
                base: project.edit.media.clone(),
                staged: Vec::new(),
            },
            info,
        ))
    }

    fn prepare(&mut self, project: &Project, path: &Path) -> Result<Versions, String> {
        self.staged.clear();
        if project.edit.media != self.base {
            return Err("Active media changed. Discard this checkout and start again.".into());
        }
        let mut versions = self.base.clone();
        let mut staged: Vec<TempPath> = Vec::new();
        for &name in &self.tracks {
            let output = self.dir.path().join(format!("out-{name}"));
            if !output
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
            {
                return Err(format!("Write a regular, non-empty out-{name} first."));
            }
            let mut file = tempfile::Builder::new()
                .prefix("splice-")
                .rand_bytes(16)
                .suffix(&format!("-{name}"))
                .tempfile_in(path.parent().ok_or("Missing project folder.")?)
                .map_err(error)?;
            std::io::copy(&mut fs::File::open(output).map_err(error)?, &mut file).map_err(error)?;
            file.as_file().sync_all().map_err(error)?;
            let file = file.into_temp_path();
            validate_output(&file, name, project)?;
            versions.insert(
                name.into(),
                file.file_name().unwrap().to_string_lossy().into_owned(),
            );
            staged.push(file);
        }
        // Keep ownership until the editor rechecks its revision. Disconnect
        // or discard during validation drops even the finished copies.
        self.staged = staged;
        Ok(versions)
    }
}

fn validate_output(file: &Path, name: &str, project: &Project) -> Result<(), String> {
    let fields = concat!(
        "stream=codec_name,width,height,pix_fmt,avg_frame_rate,r_frame_rate,",
        "nb_read_frames,start_time,duration,sample_rate,channels,sample_aspect_ratio",
        ":stream_side_data=rotation"
    );
    let probe = media_command("ffprobe")
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-f",
            "mov",
            "-count_frames",
        ])
        .args(["-show_entries", fields, "-of", "json"])
        .arg(file)
        .output()
        .map_err(|e| format!("Install FFprobe alongside FFmpeg to import tracks. {e}"))?;
    if !probe.status.success() || !probe.stderr.is_empty() {
        return Err(format!("Cannot decode out-{name}."));
    }
    let info: Value = serde_json::from_slice(&probe.stdout).map_err(error)?;
    let streams = info["streams"].as_array().ok_or("Missing streams.")?;
    let [s] = streams.as_slice() else {
        return Err(format!("Expected exactly one stream in out-{name}."));
    };
    let seconds = f64::from(project.frames) / f64::from(project.fps);
    let time = |field: &str| {
        s[field]
            .as_str()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(f64::INFINITY)
    };
    let video = matches!(name, SCREEN | CAMERA);
    if time("start_time").abs() > 0.001
        || (time("duration") - seconds).abs() > if video { 0.001 } else { 0.025 }
    {
        return Err(format!(
            "out-{name} must start at zero and last {seconds:.6} seconds."
        ));
    }
    if video {
        let (w, h) = if name == CAMERA {
            (640, 360)
        } else {
            (project.width, project.height)
        };
        let rate = format!("{}/1", project.fps);
        if s["codec_name"] != "h264"
            || s["pix_fmt"] != "yuv420p"
            || s["width"] != w
            || s["height"] != h
            || s["avg_frame_rate"] != rate
            || s["r_frame_rate"] != rate
            || s["nb_read_frames"]
                .as_str()
                .and_then(|v| v.parse::<u32>().ok())
                != Some(project.frames)
            || s["side_data_list"]
                .as_array()
                .is_some_and(|a| a.iter().any(|d| d["rotation"].as_i64().unwrap_or(0) != 0))
        {
            return Err(format!(
                "out-{name} needs {} H.264 yuv420p frames at {w}x{h}, {} fps.",
                project.frames, project.fps
            ));
        }
        // Pixels that are not square show letterboxed in the preview, under
        // marks placed for the whole frame, and stretched in an export.
        if !matches!(
            s["sample_aspect_ratio"].as_str(),
            None | Some("1:1" | "0:1")
        ) {
            return Err(format!(
                "out-{name} needs square pixels. End its video filter with setsar=1."
            ));
        }
    } else if s["codec_name"] != "aac"
        || s["sample_rate"] != "48000"
        || !matches!(s["channels"].as_u64(), Some(1 | 2))
    {
        return Err(format!("out-{name} needs mono or stereo 48 kHz AAC."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{export, ffmpeg, overview};

    fn fixture() -> (TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = Project::create(dir.path(), 40, 20, (320, 180), [false; 3], vec![]).unwrap();
        fs::write(dir.path().join(SCREEN), b"original").unwrap();
        (dir, path)
    }

    fn checkout() -> Operation {
        Operation::Checkout {
            tracks: vec!["screen".into(), "system".into()],
            original: false,
        }
    }

    #[test]
    fn checkout_and_discard_are_scoped_to_the_share() {
        let (_dir, path) = fixture();
        let workspace = Workspace::default();
        let info = workspace.run(&path, checkout()).unwrap();
        let input = Path::new(info["tracks"]["screen"]["input"].as_str().unwrap());
        assert!(info["tracks"]["system"]["input"].is_null());
        fs::write(input, b"altered").unwrap();
        assert_eq!(fs::read(path.with_file_name(SCREEN)).unwrap(), b"original");
        assert!(workspace.run(&path, checkout()).is_err());
        assert!(
            workspace
                .run(
                    &path,
                    Operation::Discard {
                        checkout: "other".into()
                    }
                )
                .is_err()
        );
        assert!(input.exists());
        workspace
            .run(
                &path,
                Operation::Discard {
                    checkout: info["checkout"].as_str().unwrap().into(),
                },
            )
            .unwrap();
        assert!(!input.exists());
        let next = workspace.run(&path, checkout()).unwrap();
        drop(workspace);
        assert!(!Path::new(next["manifest"].as_str().unwrap()).exists());
    }

    #[test]
    #[ignore = "requires FFmpeg and FFprobe with H.264"]
    fn a_replacement_video_needs_square_pixels() {
        let (dir, path) = fixture();
        let project = Project::read(&path).unwrap();
        let render = |name: &str, filter: &str| {
            let file = dir.path().join(name);
            let made = media_command("ffmpeg")
                .args(["-v", "error", "-f", "lavfi", "-i"])
                .arg("testsrc=size=160x120:rate=20")
                .args(["-t", "2", "-vf", filter, "-pix_fmt", "yuv420p"])
                .arg(&file)
                .status()
                .unwrap();
            assert!(made.success());
            file
        };
        // Other footage scaled straight to the project's size: FFmpeg keeps
        // its shape by making the pixels narrow, and players letterbox it.
        let narrow = render("narrow.mp4", "scale=320:180");
        let error = validate_output(&narrow, SCREEN, &project).unwrap_err();
        assert!(error.contains("square pixels"), "{error}");
        let square = render("square.mp4", "scale=320:180,setsar=1");
        validate_output(&square, SCREEN, &project).unwrap();
    }

    #[test]
    fn a_project_whose_replaced_track_is_gone_can_go_back_to_the_recording() {
        let (dir, path) = fixture();
        let replaced = "splice-abcdefghijklmnop-screen.mp4";
        fs::write(dir.path().join(replaced), b"replaced").unwrap();
        let mut project = Project::load(&path).unwrap();
        project.edit.media.insert(SCREEN.into(), replaced.into());
        project.save(&path).unwrap();
        // Deleted by hand, as a large file that looks left over.
        fs::remove_file(dir.path().join(replaced)).unwrap();
        let mut edit = Project::read(&path).unwrap().edit;
        // An edit that still uses the missing file is refused, as before.
        assert!(crate::project::save_edit(&path, edit.clone()).is_err());
        // Restore original media.
        edit.media.clear();
        crate::project::save_edit(&path, edit).unwrap();
        assert!(Project::load(&path).unwrap().edit.media.is_empty());
    }

    #[test]
    fn reject_unrelated_files_missing_tracks_and_wrong_kinds() {
        let (_dir, path) = fixture();
        let mut project = Project::load(&path).unwrap();
        for name in [
            "../screen.mp4",
            "other.mp4",
            "splice-abcdefghijklmnop-camera.mp4",
            SCREEN,
        ] {
            project.edit.media.insert(SCREEN.into(), name.into());
            assert!(project.validate().is_err());
        }
        for key in ["camera", "../../somefile", "mic"] {
            assert!(Checkout::create(&project, &path, vec![key.into()], false).is_err());
        }
        assert!(base_name("splice-abcdefghijklmnop-screen.mp4").is_some());
        assert!(base_name("splice-0123456789/../aa-screen.mp4").is_none());
        assert!(base_name("splice-abcdefghijklmnop-../screen.mp4").is_none());
    }

    fn generate(path: &Path, filter: &str) {
        assert!(
            ffmpeg()
                .args([
                    "-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", filter, "-t", "2"
                ])
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
    }

    #[test]
    #[ignore = "requires FFmpeg and FFprobe with H.264 and AAC"]
    fn replacements_validate_together_survive_reopen_and_feed_preview_and_export() {
        let (dir, path) = fixture();
        generate(
            &path.with_file_name(SCREEN),
            "color=blue:size=320x180:rate=20",
        );
        let original = fs::read(path.with_file_name(SCREEN)).unwrap();
        let mut project = Project::load(&path).unwrap();
        let workspace = Workspace::default();
        let info = workspace.run(&path, checkout()).unwrap();
        let id = info["checkout"].as_str().unwrap().to_owned();
        let video = Path::new(info["tracks"]["screen"]["output"].as_str().unwrap());
        let audio = Path::new(info["tracks"]["system"]["output"].as_str().unwrap());
        let prepare = || {
            workspace.run(
                &path,
                Operation::Apply {
                    checkout: id.clone(),
                },
            )
        };
        generate(video, "color=red:size=320x180:rate=30");
        assert!(prepare().is_err());
        generate(video, "color=red:size=320x180:rate=20");
        generate(audio, "sine=frequency=440:sample_rate=44100");
        assert!(prepare().is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
        generate(audio, "sine=frequency=440:sample_rate=48000");
        let first = prepare().unwrap();
        workspace
            .run(&path, Operation::Discard { checkout: id })
            .unwrap();
        assert!(
            !path
                .with_file_name(first["media"][SCREEN].as_str().unwrap())
                .exists()
        );
        let next = workspace.run(&path, checkout()).unwrap();
        let checkout = next["checkout"].as_str().unwrap().to_owned();
        generate(
            Path::new(next["tracks"]["screen"]["output"].as_str().unwrap()),
            "color=red:size=320x180:rate=20",
        );
        generate(
            Path::new(next["tracks"]["system"]["output"].as_str().unwrap()),
            "sine=frequency=440:sample_rate=48000",
        );
        let reply = workspace
            .run(
                &path,
                Operation::Apply {
                    checkout: checkout.clone(),
                },
            )
            .unwrap();
        workspace
            .run(&path, Operation::Commit { checkout })
            .unwrap();
        project.edit.media = serde_json::from_value(reply["media"].clone()).unwrap();
        project.save(&path).unwrap();
        let mut loaded = Project::load(&path).unwrap();
        assert_eq!(loaded.version, 3);
        assert!(loaded.has(SYSTEM));
        let strip = overview::render(&loaded, &path, "screen").unwrap();
        let image = image::load_from_memory(&strip).unwrap().to_rgb8();
        assert!(image.get_pixel(5, 5)[0] > 200);
        assert!(overview::render(&loaded, &path, "system").is_ok());
        let dest = dir.path().join("export.mp4");
        export::render(&loaded, &path, &dest, export::Format::Mp4, &[], None).unwrap();
        let pixels = ffmpeg()
            .args(["-v", "error", "-i"])
            .arg(&dest)
            .args(["-frames:v", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
            .output()
            .unwrap();
        assert!(pixels.stdout[0] > 200 && pixels.stdout[2] < 50);
        let sound = ffmpeg()
            .args(["-v", "error", "-i"])
            .arg(&dest)
            .args(["-vn", "-f", "s16le", "-"])
            .output()
            .unwrap();
        assert!(sound.stdout.iter().any(|b| *b != 0));
        assert_eq!(fs::read(path.with_file_name(SCREEN)).unwrap(), original);
        loaded.edit.media.clear();
        loaded.save(&path).unwrap();
        assert_eq!(Project::load(&path).unwrap().version, 1);
    }
}
