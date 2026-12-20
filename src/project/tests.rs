use super::*;
use std::fs;

#[test]
fn edits_round_trip_and_reject_overlaps_and_missing_media() {
    let folder = tempfile::tempdir().unwrap();
    let path = Project::create(folder.path(), 40, (320, 200), false, false).unwrap();
    assert!(Project::load(&path).is_err());
    let screen = folder.path().join(SCREEN);
    fs::write(&screen, b"original").unwrap();
    let mut project = Project::load(&path).unwrap();
    project.edit.clips[0].end = 10;
    project.edit.clips.push(Clip {
        start: 30,
        end: 40,
        muted: true,
        hidden: false,
    });
    project.save(&path).unwrap();
    project.edit.clips[1].start = 9;
    assert!(project.save(&path).is_err());
    let loaded = Project::load(&path).unwrap();
    assert_eq!(loaded.edit.clips[1].start, 30);
    assert!(loaded.edit.clips[1].muted);
    assert_eq!(fs::read(screen).unwrap(), b"original");
}

#[test]
fn preview_seeks_and_handles_a_request_past_the_end() {
    let tmp = NamedTempFile::new().unwrap();
    fs::write(tmp.path(), b"0123456789").unwrap();
    let read = |range: &str| {
        let request = Request::builder()
            .header("Range", range)
            .body(vec![])
            .unwrap();
        read_range(tmp.reopen().unwrap(), &request, SCREEN).unwrap()
    };
    let response = read("bytes=3-5");
    assert_eq!(response.headers()["content-range"], "bytes 3-5/10");
    assert_eq!(response.body(), b"345");
    assert_eq!(read("bytes=8-").body(), b"89");
    assert_eq!(read("bytes=10-").status(), 416);
}

#[test]
#[ignore = "requires FFmpeg and FFprobe with H.264, AAC, VP9 and Opus"]
fn render_cut_with_camera_and_audio_then_reopen_and_export_screen_only() {
    let folder = tempfile::tempdir().unwrap();
    for (name, input) in [
        (SCREEN, "color=blue:size=320x180:rate=20"),
        (CAMERA, "color=red:size=640x360:rate=20"),
        (AUDIO, "sine=frequency=880:sample_rate=48000"),
    ] {
        assert!(
            ffmpeg()
                .args(["-v", "error", "-f", "lavfi", "-i", input, "-t", "2"])
                .arg(folder.path().join(name))
                .status()
                .unwrap()
                .success()
        );
    }
    let path = Project::create(folder.path(), 40, (320, 180), true, true)
        .unwrap()
        .canonicalize()
        .unwrap();
    let mut project = Project::load(&path).unwrap();
    project.edit.clips[0].end = 10;
    project.edit.clips.push(Clip {
        start: 30,
        end: 40,
        muted: true,
        hidden: true,
    });
    project.save(&path).unwrap();
    let mut loaded = Project::load(&path).unwrap();
    assert!(export::render(&loaded, &path, &folder.path().join(SCREEN), false).is_err());
    let result = folder.path().join("out.mp4");
    export::render(&loaded, &path, &result, false).unwrap();
    let probe = |p: &Path| {
        let out = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name:format=duration",
                "-of",
                "json",
            ])
            .arg(p)
            .output()
            .unwrap();
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let info = probe(&result);
    assert_eq!(info["streams"][0]["codec_name"], "h264");
    assert_eq!(info["streams"][1]["codec_name"], "aac");
    let duration = info["format"]["duration"]
        .as_str()
        .unwrap()
        .parse::<f64>()
        .unwrap();
    assert!((duration - 1.).abs() < 0.05);
    let pixels = ffmpeg()
        .args(["-v", "error", "-i"])
        .arg(&result)
        .args([
            "-vf",
            "crop=2:2:280:144",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "-",
        ])
        .output()
        .unwrap()
        .stdout;
    assert_eq!(pixels.len(), 20 * 12);
    assert!(pixels[0] > 200 && pixels[10 * 12 + 2] > 200);
    let samples = ffmpeg()
        .args(["-v", "error", "-i"])
        .arg(&result)
        .args(["-f", "s16le", "-"])
        .output()
        .unwrap()
        .stdout;
    assert!(samples[2000..40000].iter().any(|&v| v != 0));
    assert!(samples[60000..90000].iter().all(|&v| v == 0));
    loaded.edit.clips[0].muted = true;
    loaded.edit.clips[0].hidden = true;
    let webm = folder.path().join("screen-only.webm");
    export::render(&loaded, &path, &webm, true).unwrap();
    let info = probe(&webm);
    assert_eq!(info["streams"].as_array().unwrap().len(), 1);
    assert_eq!(info["streams"][0]["codec_name"], "vp9");
}
