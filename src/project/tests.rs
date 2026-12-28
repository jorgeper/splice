use super::*;
use export::Format;
use std::fs;

#[test]
fn edits_round_trip_and_reject_overlaps_and_missing_media() {
    let folder = tempfile::tempdir().unwrap();
    let path = Project::create(
        folder.path(),
        40,
        20,
        (320, 200),
        [false, false, false],
        vec![],
    )
    .unwrap();
    assert!(Project::load(&path).is_err());
    let screen = folder.path().join(SCREEN);
    fs::write(&screen, b"original").unwrap();
    let mut project = Project::load(&path).unwrap();
    project.edit.clips[0].end = 10;
    project.edit.clips.push(Clip {
        start: 30,
        end: 40,
        muted: true,
        system_muted: false,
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
fn older_projects_accept_crops_and_annotations_only_within_the_edited_timeline() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(FILE);
    fs::write(folder.path().join(SCREEN), b"original").unwrap();
    fs::write(folder.path().join(CAMERA), b"camera").unwrap();
    fs::write(&path, r#"{"version":1,"frames":40,"fps":20,"width":320,"height":180,"camera":true,"audio":false,
        "edit":{"clips":[{"start":20,"end":40,"muted":false,"hidden":false}],"x":97,"y":97,"size":25}}"#).unwrap();
    let mut project = Project::load(&path).unwrap();
    assert_eq!(project.edit.crop.right, 100);
    assert!(project.edit.annotations.is_empty());
    assert_eq!(
        (project.edit.mic_gain, project.edit.system_gain),
        (100, 100)
    );
    assert!(
        project.cursor.is_empty()
            && project.edit.effects.is_empty()
            && project.edit.sounds.is_empty()
    );
    project.edit.annotations.push(Annotation {
        ai_only: true,
        guide_note: "Start here".into(),
        tool: Tool::Text,
        start: 10,
        end: 20,
        text: "Click here".into(),
        color: "#ff5349".into(),
        points: vec![[80, 90]],
        size: 3,
        fade: true,
        appearance: None,
        keys: vec![],
    });
    project.edit.crop.left = 40;
    project.save(&path).unwrap();
    project.edit.crop.left = 99;
    assert!(project.save(&path).is_err());
    project.edit.crop.left = 0;
    project.edit.annotations[0].end = 21;
    assert!(project.save(&path).is_err());
    let mut loaded = Project::load(&path).unwrap();
    assert_eq!(loaded.version, 2);
    assert!(loaded.edit.annotations[0].ai_only);
    assert_eq!(loaded.edit.annotations[0].guide_note, "Start here");
    assert_eq!(loaded.edit.output_marks().count(), 0);
    assert_eq!(loaded.edit.crop.left, 40);
    assert_eq!(loaded.edit.annotations[0].text, "Click here");
    loaded.edit.annotations.clear();
    loaded.save(&path).unwrap();
    assert_eq!(Project::load(&path).unwrap().version, 1);
}

#[test]
fn numbered_marks_preserve_appearance_and_redactions_cannot_fade() {
    let folder = tempfile::tempdir().unwrap();
    let path = Project::create(
        folder.path(),
        40,
        20,
        (320, 180),
        [false, false, false],
        vec![],
    )
    .unwrap();
    fs::write(folder.path().join(SCREEN), b"original").unwrap();
    let mut project = Project::load(&path).unwrap();
    project.edit.annotations.push(serde_json::from_str(r##"{
        "tool":"step","start":2,"end":20,"text":"","points":[[80,90]],"size":6,"color":"#ff3344","fade":true,
        "appearance":{"weight":4,"style":"solid","smooth":true,"shape":"classic","brush":"ink","ends":"tip","number":7}
    }"##).unwrap());
    project.save(&path).unwrap();
    let mut loaded = Project::load(&path).unwrap();
    let mark = &mut loaded.edit.annotations[0];
    assert_eq!(mark.appearance.as_ref().unwrap().number, Some(7));
    mark.tool = Tool::Redact;
    mark.points.push([160, 110]);
    assert!(loaded.validate().is_err());
    loaded.edit.annotations[0].fade = false;
    loaded.validate().unwrap();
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
#[ignore = "requires FFmpeg and FFprobe with H.264, AAC, VP9, Opus and GIF"]
fn preview_tracks_and_export_cuts_with_cropped_camera_audio_and_timed_layers() {
    let folder = tempfile::tempdir().unwrap();
    for (name, input) in [
        (SCREEN, "color=blue:size=320x180:rate=20"),
        (
            CAMERA,
            "color=red:size=640x360:rate=20,drawbox=x=0:y=0:w=320:h=360:color=yellow:t=fill",
        ),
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
    let path = Project::create(
        folder.path(),
        40,
        20,
        (320, 180),
        [true, true, false],
        vec![],
    )
    .unwrap()
    .canonicalize()
    .unwrap();
    let mut project = Project::load(&path).unwrap();
    for (track, dimensions) in [
        ("screen", (1152, 432)),
        ("camera", (1152, 432)),
        ("audio", (2048, 64)),
    ] {
        let png = overview::render(&project, &path, track).unwrap();
        let pixels = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(pixels.dimensions(), dimensions);
        assert!(
            pixels
                .pixels()
                .any(|p| p[3] > 0 && p[0].max(p[1]).max(p[2]) > 100)
        );
    }
    project.edit.crop.left = 50;
    project.edit.clips[0].end = 10;
    project.edit.clips.push(Clip {
        start: 30,
        end: 40,
        muted: true,
        system_muted: false,
        hidden: true,
    });
    project.save(&path).unwrap();
    let mut loaded = Project::load(&path).unwrap();
    assert!(
        export::render(
            &loaded,
            &path,
            &folder.path().join(SCREEN),
            Format::Mp4,
            &[],
            None
        )
        .is_err()
    );
    let result = folder.path().join("out.mp4");
    let mut layers = vec![];
    for (start, end, fade, rgba) in [
        (3, 17, true, [0, 255, 0, 255]),
        (9, 11, false, [255, 0, 0, 255]),
    ] {
        loaded.edit.annotations.push(Annotation {
            ai_only: false,
            guide_note: String::new(),
            tool: Tool::Box,
            start,
            end,
            fade,
            appearance: None,
            keys: vec![],
            points: vec![[20, 20], [60, 60]],
            color: "#00ff00".into(),
            text: String::new(),
            size: 4,
        });
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(40, 40, image::Rgba(rgba))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        layers.push(export::Layer {
            x: 20,
            y: 20,
            png: png.into_inner(),
        });
    }
    let mut guide = loaded.edit.annotations[1].clone();
    guide.ai_only = true;
    loaded.edit.annotations.insert(0, guide);
    export::render(&loaded, &path, &result, Format::Mp4, &layers, None).unwrap();
    let probe = |p: &Path| {
        let out = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,width,height:format=duration",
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
        .args(["-pix_fmt", "rgb24", "-f", "rawvideo", "-"])
        .output()
        .unwrap()
        .stdout;
    let pixel = |frame: usize, x: usize, y: usize| {
        let offset = ((frame * 180 + y) * 320 + x) * 3;
        &pixels[offset..offset + 3]
    };
    assert_eq!(pixels.len(), 20 * 320 * 180 * 3);
    assert!(pixel(0, 260, 144)[2] > 200); // Cropped away.
    assert!(pixel(0, 280, 144)[0] > 200 && pixel(0, 280, 144)[1] < 30);
    assert!(pixel(10, 280, 144)[2] > 200); // Hidden after the cut.
    assert!(pixel(2, 40, 40)[2] > 200);
    assert!((90..=170).contains(&pixel(5, 40, 40)[1]));
    assert!(pixel(8, 40, 40)[1] > 200);
    for frame in 9..11 {
        assert!(pixel(frame, 40, 40)[0] > 200);
    }
    assert!(pixel(11, 40, 40)[1] > 200);
    assert!((90..=170).contains(&pixel(15, 40, 40)[1]));
    assert!(pixel(17, 40, 40)[2] > 200);
    let samples = ffmpeg()
        .args(["-v", "error", "-i"])
        .arg(&result)
        .args(["-f", "s16le", "-"])
        .output()
        .unwrap()
        .stdout;
    assert!(samples[2000..40000].iter().any(|&v| v != 0));
    assert!(samples[60000..90000].iter().all(|&v| v == 0));
    // Independent sources can alternate, mix, or stand alone.
    fs::copy(folder.path().join(AUDIO), folder.path().join(SYSTEM)).unwrap();
    loaded.system = true;
    loaded.edit.mic_gain = 50;
    loaded.edit.system_gain = 150;
    loaded.edit.clips[0].system_muted = true;
    let mix = folder.path().join("mix.mp4");
    export::render(&loaded, &path, &mix, Format::Mp4, &layers, None).unwrap();
    let mixed = ffmpeg()
        .args(["-v", "error", "-i"])
        .arg(&mix)
        .args(["-ac", "1", "-f", "s16le", "-"])
        .output()
        .unwrap()
        .stdout;
    assert!(mixed[2000..40000].iter().any(|&v| v != 0));
    assert!(mixed[60000..90000].iter().any(|&v| v != 0));
    let peak = |bytes: &[u8]| {
        bytes
            .chunks_exact(2)
            .map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs())
            .max()
            .unwrap()
    };
    let ratio = peak(&mixed[60000..90000]) as f64 / peak(&mixed[2000..40000]) as f64;
    assert!(
        (2.5..3.5).contains(&ratio),
        "expected 3:1 gain, got {ratio}"
    );
    loaded.audio = false;
    export::render(&loaded, &path, &mix, Format::Mp4, &layers, None).unwrap();
    let playback = ffmpeg()
        .args(["-v", "error", "-i"])
        .arg(&mix)
        .args(["-ac", "1", "-f", "s16le", "-"])
        .output()
        .unwrap()
        .stdout;
    assert!(playback[2000..40000].iter().all(|&v| v == 0));
    assert!(playback[60000..90000].iter().any(|&v| v != 0));
    loaded.system = false;
    loaded.audio = true;
    loaded.edit.frame_crop = Some(crate::Region {
        x: 10,
        y: 20,
        width: 300,
        height: 150,
    });
    let gif = folder.path().join("edited.gif");
    export::render(&loaded, &path, &gif, Format::Gif, &layers, None).unwrap();
    let info = probe(&gif);
    assert_eq!(info["streams"].as_array().unwrap().len(), 1);
    assert_eq!(info["streams"][0]["codec_name"], "gif");
    use image::AnimationDecoder;
    let frames =
        image::codecs::gif::GifDecoder::new(std::io::BufReader::new(File::open(gif).unwrap()))
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap();
    assert_eq!(frames.len(), 20);
    assert_eq!(frames[0].buffer().dimensions(), (300, 150));
    assert_eq!(frames[0].delay().numer_denom_ms(), (50, 1));
    assert!(frames[0].buffer()[(270, 124)][0] > 200);
    assert!(frames[10].buffer()[(270, 124)][2] > 200);
    assert!(frames[8].buffer()[(30, 20)][1] > 200);
    assert!(frames[9].buffer()[(30, 20)][0] > 200);
    assert!(frames[17].buffer()[(30, 20)][2] > 200);

    loaded.edit.clips[0].muted = true;
    loaded.edit.clips[0].hidden = true;
    loaded.edit.annotations.clear();
    loaded.edit.frame_crop = Some(crate::Region {
        x: 10,
        y: 20,
        width: 200,
        height: 120,
    });
    let webm = folder.path().join("screen-only.webm");
    export::render(&loaded, &path, &webm, Format::Webm, &[], None).unwrap();
    let info = probe(&webm);
    assert_eq!(info["streams"].as_array().unwrap().len(), 1);
    assert_eq!(info["streams"][0]["codec_name"], "vp9");
    assert_eq!(info["streams"][0]["width"], 200);
    assert_eq!(info["streams"][0]["height"], 120);
}

#[test]
#[ignore = "requires FFmpeg and FFprobe"]
fn youtube_versions_keep_source_rate_and_trim_both_streams() {
    for fps in [30, 60] {
        let folder = tempfile::tempdir().unwrap();
        for (name, input) in [
            (SCREEN, format!("testsrc2=size=320x180:rate={fps}")),
            (SYSTEM, "sine=frequency=440:sample_rate=48000".into()),
        ] {
            assert!(
                ffmpeg()
                    .args(["-v", "error", "-f", "lavfi", "-i", &input, "-t", "1"])
                    .arg(folder.path().join(name))
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let path = Project::create(
            folder.path(),
            fps,
            fps,
            (320, 180),
            [false, false, true],
            vec![],
        )
        .unwrap();
        let project = Project::load(&path).unwrap();
        for short in [true, false] {
            let dest = folder.path().join("version.mp4");
            let preset = export::Preset {
                short,
                quality: 720,
                fill: short,
                focus: 80,
                start: fps / 2,
                end: fps,
            };
            export::render(&project, &path, &dest, Format::Youtube(preset), &[], None).unwrap();
            let out = Command::new("ffprobe")
                .args(["-v", "error", "-show_streams", "-of", "json"])
                .arg(dest)
                .output()
                .unwrap();
            let data: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let video = &data["streams"][0];
            let audio = &data["streams"][1];
            assert_eq!(video["width"], if short { 720 } else { 1280 });
            assert_eq!(video["height"], if short { 1280 } else { 720 });
            assert_eq!(video["nb_frames"], (fps / 2).to_string());
            assert_eq!(video["avg_frame_rate"], format!("{fps}/1"));
            assert_eq!(video["codec_name"], "h264");
            assert_eq!(audio["codec_name"], "aac");
            assert_eq!(audio["sample_rate"], "48000");
            assert_eq!(audio["channels"], 2);
            assert!(
                (audio["duration"].as_str().unwrap().parse::<f64>().unwrap() - 0.5).abs() < 0.03
            );
        }
    }
}

#[test]
#[ignore = "requires FFmpeg with H.264 and AAC"]
fn animated_patches_follow_mouse_transitions_and_sound_only_mix() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path();
    assert!(ffmpeg().args(["-v","error","-f","lavfi","-i",
        "color=blue:size=160x90:rate=20,drawbox=x=80:y=0:w=80:h=90:color=red:t=fill,drawbox=x=0:y=0:w=160:h=90:color=yellow:t=fill:enable='gte(n,20)'",
        "-t","2"]).arg(dir.join(SCREEN)).status().unwrap().success());
    let path = Project::create(
        dir,
        40,
        20,
        (160, 90),
        [false; 3],
        vec![[0, 0, 40], [10, 0, 40], [15, 155, 40]],
    )
    .unwrap();
    let mut p = Project::load(&path).unwrap();
    p.edit.annotations.push(
        serde_json::from_str(
            r##"{
        "tool":"box","start":3,"end":5,"text":"","points":[[10,10],[30,30]],"size":4,
        "color":"#ffffff","fade":false,"keys":[
        {"at":3,"points":[[10,10],[30,30]],"size":4,"color":"#ffffff","weight":4,"ease":"linear"},
        {"at":4,"points":[[20,20],[40,40]],"size":4,"color":"#ffffff","weight":4,"ease":"bounce"}]
    }"##,
        )
        .unwrap(),
    );
    let mut png = std::io::Cursor::new(Vec::new());
    for color in [[0, 255, 0, 255], [255, 255, 255, 255]] {
        image::RgbaImage::from_pixel(20, 20, image::Rgba(color))
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
    }
    fs::write(dir.join("0"), png.into_inner()).unwrap();
    let layers = [export::Layer {
        x: 10,
        y: 10,
        png: vec![],
    }];
    let tone = (0..12000)
        .flat_map(|i| ((i as f32 * 0.3).sin() * 0.5).to_le_bytes())
        .collect::<Vec<_>>();
    fs::write(dir.join("32"), tone).unwrap();
    p.edit.sounds.push(Effect {
        kind: "chime".into(),
        start: 10,
        end: 20,
        amount: 65,
    });
    for (kind, start, end, amount) in [
        ("fadeIn", 0, 3, 100),
        ("follow", 8, 18, 200),
        ("dissolve", 20, 25, 100),
        ("vivid", 26, 27, 50),
        ("mono", 27, 28, 100),
        ("zoom", 28, 29, 180),
        ("hue", 29, 33, 100),
        ("negative", 33, 34, 50),
        ("flash", 34, 37, 100),
        ("blur", 36, 37, 55),
        ("fadeOut", 37, 40, 100),
    ] {
        p.edit.effects.push(Effect {
            kind: kind.into(),
            start,
            end,
            amount,
        });
    }
    p.save(&path).unwrap();
    let p = Project::load(&path).unwrap();
    let result = dir.join("effects.mp4");
    export::render(&p, &path, &result, Format::Mp4, &layers, Some(dir)).unwrap();
    let decode = |args: &[&str]| {
        ffmpeg()
            .args(["-v", "error", "-i"])
            .arg(&result)
            .args(args)
            .output()
            .unwrap()
            .stdout
    };
    let pixels = decode(&["-pix_fmt", "rgb24", "-f", "rawvideo", "-"]);
    assert_eq!(pixels.len(), 40 * 160 * 90 * 3);
    let pixel = |frame: usize, x: usize| {
        let offset = ((frame * 90 + 20) * 160 + x) * 3;
        &pixels[offset..offset + 3]
    };
    assert!(pixel(0, 20)[2] < 20);
    assert!(pixel(3, 20)[1] > 220 && pixel(3, 20)[0] < 20);
    assert!(pixel(4, 20)[0] > 220);
    assert!(pixel(9, 130)[2] > 220, "left zoom {:?}", pixel(9, 130));
    assert!(pixel(16, 20)[0] > 220, "right zoom {:?}", pixel(16, 20));
    assert!(pixel(20, 20)[2] > 220, "outgoing {:?}", pixel(20, 20));
    assert!(
        (90..160).contains(&pixel(22, 20)[2]),
        "blend {:?}",
        pixel(22, 20)
    );
    assert!(pixel(25, 20)[2] < 20);
    assert!(pixel(39, 20)[0] < 20);
    let audio = decode(&["-ac", "1", "-f", "s16le", "-"]);
    assert!(audio[2000..40000].iter().all(|v| *v == 0));
    assert!(audio[52000..84000].iter().any(|v| *v != 0));
    assert!(audio[108000..180000].iter().all(|v| *v == 0));
}

#[test]
#[ignore = "requires FFmpeg with H.264 and GIF"]
fn a_gif_plays_at_the_speed_of_the_video() {
    use image::AnimationDecoder;
    for (fps, shown) in [(20, 20), (30, 30), (60, 30)] {
        let folder = tempfile::tempdir().unwrap();
        assert!(
            ffmpeg()
                .args(["-v", "error", "-f", "lavfi", "-i"])
                .arg(format!("testsrc2=size=320x180:rate={fps}"))
                .args(["-t", "1"])
                .arg(folder.path().join(SCREEN))
                .status()
                .unwrap()
                .success()
        );
        let path =
            Project::create(folder.path(), fps, fps, (320, 180), [false; 3], vec![]).unwrap();
        let project = Project::load(&path).unwrap();
        let gif = folder.path().join("second.gif");
        export::render(&project, &path, &gif, Format::Gif, &[], None).unwrap();
        let delays: Vec<u32> =
            image::codecs::gif::GifDecoder::new(std::io::BufReader::new(File::open(gif).unwrap()))
                .unwrap()
                .into_frames()
                .map(|frame| frame.unwrap().delay().numer_denom_ms().0)
                .collect();
        // Browsers show a frame of a hundredth of a second for a tenth of one.
        assert!(delays.iter().all(|&ms| ms >= 20), "{fps} fps: {delays:?}");
        assert_eq!(delays.len(), shown, "{fps} fps");
        assert!(
            (980..=1020).contains(&delays.iter().sum::<u32>()),
            "{fps} fps"
        );
    }
}

#[test]
#[cfg(windows)]
fn an_export_onto_a_file_that_is_open_is_kept_under_another_name() {
    use std::os::windows::fs::OpenOptionsExt;
    let folder = tempfile::tempdir().unwrap();
    let wanted = folder.path().join("demo.mp4");
    fs::write(&wanted, b"the one before").unwrap();
    // As a player holds the file it shows: others may read it, not replace it.
    let player = File::options()
        .read(true)
        .share_mode(1)
        .open(&wanted)
        .unwrap();
    let finished = tempfile::Builder::new()
        .suffix(".mp4")
        .tempfile_in(folder.path())
        .unwrap()
        .into_temp_path();
    fs::write(&finished, b"minutes of encoding").unwrap();
    let said = export::place(finished, &wanted).unwrap_err();
    assert!(said.contains("saved as demo (2).mp4"), "{said}");
    assert_eq!(
        fs::read(folder.path().join("demo (2).mp4")).unwrap(),
        b"minutes of encoding"
    );
    assert_eq!(fs::read(&wanted).unwrap(), b"the one before");
    drop(player);
    // With nothing in the way the file goes where it was asked for.
    let again = tempfile::Builder::new()
        .tempfile_in(folder.path())
        .unwrap()
        .into_temp_path();
    fs::write(&again, b"new").unwrap();
    export::place(again, &wanted).unwrap();
    assert_eq!(fs::read(&wanted).unwrap(), b"new");
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
}
