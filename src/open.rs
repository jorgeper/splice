//! Opens an image file that is already on the disk in the screenshot editor.
//!
//! Windows starts Splice with the file's path when it is chosen under Open
//! with (see `installer/open-with.nsh`). The file is only ever read: the
//! editor gets a PNG made from it, and saving writes a new file.
#![cfg_attr(not(windows), allow(dead_code))]

use super::editor;
use image::{
    DynamicImage, ImageDecoder, ImageEncoder, ImageError, ImageReader, codecs::png::PngEncoder,
    metadata::Orientation,
};
use std::ffi::OsString;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

/// The extensions of the types Splice opens.
const TYPES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "gif"];
/// A canvas in the web view holds no longer side.
const MAX_SIDE: u32 = 65_535;
/// Half a gigabyte once every pixel is four bytes.
const MAX_PIXELS: u64 = 1 << 27;

/// The files named on a command line, the program itself left out. Splice has
/// no options, so everything else is a file. A name without a folder is in
/// the folder the command was given in.
pub fn files(args: impl IntoIterator<Item = OsString>, folder: &Path) -> Vec<PathBuf> {
    args.into_iter()
        .skip(1)
        .filter(|arg| !arg.is_empty())
        .map(|arg| folder.join(arg))
        .collect()
}

/// Asks for images to open. Windows starts in the folder used last.
pub fn pick(app: &AppHandle) {
    let handle = app.clone();
    app.dialog()
        .file()
        .set_title("Open image")
        .add_filter("Images", &TYPES)
        .pick_files(move |chosen| {
            let files = chosen.unwrap_or_default().into_iter();
            open(
                &handle,
                files.filter_map(|file| file.into_path().ok()).collect(),
            );
        });
}

/// Opens each file in an editor of its own, and says which could not be
/// opened. Returns at once: a large photo takes a moment to read.
pub fn open(app: &AppHandle, files: Vec<PathBuf>) {
    for file in files {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(message) = read(&file).and_then(|png| editor::open_file(&app, png, file)) {
                say(&app, message);
            }
        });
    }
}

/// Shows one message after the other, and returns once it is read. Several files chosen at once can fail
/// in the same moment, and of message boxes opened together Windows may leave
/// one out.
pub fn say(app: &AppHandle, message: String) {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    app.dialog()
        .message(message)
        .title("Splice")
        .blocking_show();
}

pub fn name(file: &Path) -> String {
    file.file_name()
        .unwrap_or(file.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Reads an image file as the PNG the editor works on: the first frame of an
/// animation, turned the way a camera says it was held. The error is a
/// message for the person.
fn read(file: &Path) -> Result<Vec<u8>, String> {
    let name = name(file);
    let source = File::open(file).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("Splice could not find {name}."),
        _ => format!("Splice could not read {name} ({e})."),
    })?;
    decode(source, file).map_err(|e| match e {
        ImageError::Limits(_) => format!("{name} is too large for Splice to open."),
        _ => format!(
            "Splice could not open {name}. It is damaged, or it is not a PNG, JPG, WebP, BMP or \
             GIF image."
        ),
    })
}

fn decode(source: File, file: &Path) -> Result<Vec<u8>, ImageError> {
    let mut reader = ImageReader::new(BufReader::new(source));
    // What is in the file decides, and its name only when that says nothing.
    if let Ok(format) = image::ImageFormat::from_path(file) {
        reader.set_format(format);
    }
    let mut decoder = reader.with_guessed_format()?.into_decoder()?;
    let (width, height) = decoder.dimensions();
    if width.max(height) > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(ImageError::Limits(image::error::LimitError::from_kind(
            image::error::LimitErrorKind::DimensionError,
        )));
    }
    // Neither is worth losing the picture for when it cannot be read.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let profile = decoder.icc_profile().ok().flatten();
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);

    let mut png = Vec::new();
    let mut encoder = PngEncoder::new(&mut png);
    // Phones store photos in wider colours than sRGB, which look dull when the
    // profile that says so is dropped. The pixels are RGB from here on, so a
    // profile for print or for greys no longer describes them.
    if let Some(profile) = profile.filter(|profile| profile.get(16..20) == Some(b"RGB ")) {
        let _ = encoder.set_icc_profile(profile);
    }
    DynamicImage::ImageRgba8(image.into_rgba8()).write_with_encoder(encoder)?;
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{
        ImageFormat, Rgb, RgbImage, Rgba, RgbaImage,
        codecs::{gif::GifEncoder, jpeg::JpegEncoder},
    };

    const RED: [u8; 3] = [220, 30, 30];
    const BLUE: [u8; 3] = [30, 30, 220];

    /// Red on the left and blue on the right.
    fn halves() -> RgbImage {
        RgbImage::from_fn(64, 32, |x, _| Rgb(if x < 32 { RED } else { BLUE }))
    }
    fn opened(file: &Path) -> RgbaImage {
        image::load_from_memory_with_format(&read(file).unwrap(), ImageFormat::Png)
            .unwrap()
            .into_rgba8()
    }
    /// JPEG does not keep a colour exactly.
    fn close(pixel: &Rgba<u8>, colour: [u8; 3]) -> bool {
        pixel.0[3] == 255 && (0..3).all(|i| pixel.0[i].abs_diff(colour[i]) < 12)
    }

    #[test]
    fn every_type_opens_and_the_file_stays_as_it_was() {
        let folder = tempfile::tempdir().unwrap();
        for extension in TYPES {
            let file = folder.path().join(format!("halves.{extension}"));
            halves().save(&file).unwrap();
            let before = std::fs::read(&file).unwrap();
            let image = opened(&file);
            assert_eq!(image.dimensions(), (64, 32), "{extension}");
            assert!(close(image.get_pixel(4, 16), RED), "{extension}");
            assert!(close(image.get_pixel(60, 16), BLUE), "{extension}");
            assert_eq!(std::fs::read(&file).unwrap(), before, "{extension}");
        }
    }

    #[test]
    fn a_photo_stored_turned_opens_upright() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("phone.jpg");
        let mut encoder = JpegEncoder::new_with_quality(File::create(&file).unwrap(), 95);
        // One entry: orientation (0x0112), a short, 6. Turn it right to view it.
        encoder
            .set_exif_metadata(
                b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec(),
            )
            .unwrap();
        halves().write_with_encoder(encoder).unwrap();
        let image = opened(&file);
        assert_eq!(image.dimensions(), (32, 64));
        assert!(close(image.get_pixel(16, 4), RED));
        assert!(close(image.get_pixel(16, 60), BLUE));
    }

    #[test]
    fn an_animation_opens_as_its_first_frame() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("two.gif");
        let mut encoder = GifEncoder::new(File::create(&file).unwrap());
        for [r, g, b] in [RED, BLUE] {
            let frame = RgbaImage::from_pixel(8, 8, Rgba([r, g, b, 255]));
            encoder.encode_frame(image::Frame::new(frame)).unwrap();
        }
        drop(encoder);
        assert!(close(opened(&file).get_pixel(4, 4), RED));
    }

    #[test]
    fn transparency_and_the_colour_profile_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("wide.png");
        let mut profile = vec![0; 128];
        profile[16..20].copy_from_slice(b"RGB ");
        let mut encoder = PngEncoder::new(File::create(&file).unwrap());
        encoder.set_icc_profile(profile.clone()).unwrap();
        RgbaImage::from_pixel(4, 4, Rgba([1, 2, 3, 40]))
            .write_with_encoder(encoder)
            .unwrap();
        let png = read(&file).unwrap();
        let mut decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&png)).unwrap();
        assert_eq!(decoder.icc_profile().unwrap(), Some(profile));
        assert_eq!(opened(&file).get_pixel(0, 0), &Rgba([1, 2, 3, 40]));
    }

    #[test]
    fn a_wrong_extension_does_not_matter() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("really-a-png.jpg");
        halves().save_with_format(&file, ImageFormat::Png).unwrap();
        assert_eq!(opened(&file).dimensions(), (64, 32));
    }

    #[test]
    fn what_cannot_be_opened_is_said_in_plain_words() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);

        std::fs::write(path("notes.png"), "no picture in here").unwrap();
        std::fs::write(path("empty.jpg"), "").unwrap();
        halves().save(path("whole.png")).unwrap();
        let whole = std::fs::read(path("whole.png")).unwrap();
        std::fs::write(path("half.png"), &whole[..whole.len() / 2]).unwrap();
        for name in ["notes.png", "empty.jpg", "half.png"] {
            let message = read(&path(name)).unwrap_err();
            assert!(
                message.starts_with(&format!("Splice could not open {name}. It is damaged")),
                "{message}"
            );
        }

        assert_eq!(
            read(&path("gone.png")).unwrap_err(),
            "Splice could not find gone.png."
        );

        // A bitmap that says it is 60,000 pixels on each side.
        halves().save(path("huge.bmp")).unwrap();
        let mut huge = std::fs::read(path("huge.bmp")).unwrap();
        huge[18..22].copy_from_slice(&60_000u32.to_le_bytes());
        huge[22..26].copy_from_slice(&60_000u32.to_le_bytes());
        std::fs::write(path("huge.bmp"), huge).unwrap();
        assert_eq!(
            read(&path("huge.bmp")).unwrap_err(),
            "huge.bmp is too large for Splice to open."
        );
    }

    #[test]
    fn a_command_line_names_its_files() {
        let folder = std::env::temp_dir();
        let whole = folder.join("two words.png");
        let args = ["splice.exe".into(), whole.clone().into(), "near.jpg".into()];
        assert_eq!(files(args, &folder), [whole, folder.join("near.jpg")]);
        assert!(files(["splice.exe".into()], &folder).is_empty());
        assert!(files([], &folder).is_empty());
    }

    #[test]
    fn the_installer_offers_splice_for_these_types_and_takes_none_over() {
        let hooks = include_str!("../installer/open-with.nsh");
        let mut offered: Vec<_> = hooks
            .lines()
            .filter_map(|line| line.trim().strip_prefix("!insertmacro ${ACTION} \""))
            .filter_map(|rest| rest.split('"').next())
            .collect();
        let mut types = TYPES;
        offered.sort_unstable();
        types.sort_unstable();
        assert_eq!(offered, types);
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let bundle = &config["bundle"];
        assert_eq!(
            bundle["windows"]["nsis"]["installerHooks"],
            "installer/open-with.nsh"
        );
        // Tauri's own associations make the app the default for each type.
        assert!(bundle.get("fileAssociations").is_none());
    }
}
