use super::error;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

pub const DEFAULT_SHORTCUT: &str = "CommandOrControl+Alt+Shift+S";
pub const DEFAULT_SCREEN_SHORTCUT: &str = "CommandOrControl+Alt+Shift+F";
pub const DEFAULT_RECORD_SHORTCUT: &str = "CommandOrControl+Alt+Shift+R";

/// What a global shortcut starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Action {
    Region,
    Screen,
    Record,
}
impl Action {
    const ALL: [Action; 3] = [Action::Region, Action::Screen, Action::Record];
    fn shortcut(self, settings: &Settings) -> &str {
        match self {
            Action::Region => &settings.shortcut,
            Action::Screen => &settings.screen_shortcut,
            Action::Record => &settings.record_shortcut,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Action::Region => "region capture",
            Action::Screen => "full-screen capture",
            Action::Record => "recording",
        }
    }
    fn run(self, app: &AppHandle) {
        match self {
            Action::Region => super::start(app),
            Action::Screen => super::capture_screen(app),
            // The same shortcut stops the recording it started.
            Action::Record => super::toggle_recording(app),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AfterCapture {
    #[default]
    Edit,
    Copy,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Starts a region capture. The name predates the full-screen shortcut.
    pub shortcut: String,
    pub screen_shortcut: String,
    /// Starts choosing an area to record, and stops a running recording.
    pub record_shortcut: String,
    /// Recordings show the mouse pointer.
    pub record_pointer: bool,
    /// `None` uses the Splice folder inside the user's Pictures folder.
    pub save_folder: Option<PathBuf>,
    pub auto_save: bool,
    pub after_capture: AfterCapture,
    /// The first-run walkthrough was finished or skipped.
    pub welcomed: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            shortcut: DEFAULT_SHORTCUT.into(),
            screen_shortcut: DEFAULT_SCREEN_SHORTCUT.into(),
            record_shortcut: DEFAULT_RECORD_SHORTCUT.into(),
            record_pointer: true,
            save_folder: None,
            auto_save: false,
            after_capture: AfterCapture::Edit,
            welcomed: false,
        }
    }
}

/// A missing field keeps its default, and so does everything in a damaged
/// file. A value this version cannot use, as a later version may have written,
/// costs that one setting and not the others.
fn parse(bytes: &[u8]) -> Settings {
    use serde_json::{Value, from_slice, from_value, to_value};
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut settings = Settings::default();
    if let (Ok(Value::Object(read)), Ok(Value::Object(mut fields))) =
        (from_slice(bytes), to_value(&settings))
    {
        for (name, value) in read {
            let Some(default) = fields.insert(name.clone(), value) else {
                fields.remove(&name);
                continue;
            };
            match from_value(Value::Object(fields.clone())) {
                Ok(with_it) => settings = with_it,
                Err(_) => {
                    fields.insert(name, default);
                }
            }
        }
    }
    if settings.shortcut.trim().is_empty() {
        settings.shortcut = DEFAULT_SHORTCUT.into();
    }
    if settings.screen_shortcut.trim().is_empty() {
        settings.screen_shortcut = DEFAULT_SCREEN_SHORTCUT.into();
    }
    if settings.record_shortcut.trim().is_empty() {
        settings.record_shortcut = DEFAULT_RECORD_SHORTCUT.into();
    }
    if settings
        .save_folder
        .as_ref()
        .is_some_and(|folder| folder.as_os_str().is_empty())
    {
        settings.save_folder = None;
    }
    settings
}

/// Reads the settings file. No file is a first start. A file that cannot be
/// read for a moment, as while another program looks at it, is tried again:
/// starting on the defaults would end in writing them over the person's own.
fn load(file: &Path) -> Settings {
    for attempt in 0.. {
        match std::fs::read(file) {
            Ok(bytes) => return parse(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound || attempt == 4 => break,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
    Settings::default()
}

/// Replaces the settings file in one step, so that a crash or a full disk
/// while writing cannot leave half a file, which would read as no settings.
fn write(file: &Path, settings: &Settings) -> std::io::Result<()> {
    use std::io::Write;
    let folder = file.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let mut next = tempfile::NamedTempFile::new_in(folder)?;
    next.write_all(&serde_json::to_vec_pretty(settings)?)?;
    next.persist(file)?;
    Ok(())
}

pub struct Store {
    file: PathBuf,
    current: Mutex<Settings>,
    /// The shortcuts the system currently delivers to Splice.
    bound: Mutex<HashMap<Action, String>>,
}

/// Whether two shortcuts are the same keys, however they are spelled.
fn same_keys(a: &str, b: &str) -> bool {
    match (a.parse::<Shortcut>(), b.parse::<Shortcut>()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.eq_ignore_ascii_case(b),
    }
}

/// Loads the saved settings and claims the capture shortcuts.
/// The error is a message for the person naming each shortcut that is taken.
pub fn init(app: &AppHandle) -> Result<(), String> {
    let file = app
        .path()
        .app_config_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("Splice"))
        .join("settings.json");
    let settings = load(&file);
    app.manage(Store {
        file,
        current: Mutex::new(settings.clone()),
        bound: Mutex::new(HashMap::new()),
    });
    let problems: Vec<String> = Action::ALL
        .into_iter()
        .filter_map(|action| {
            bind(app, action, action.shortcut(&settings))
                .err()
                .map(|e| format!("The {} shortcut is unavailable ({e}).", action.name()))
        })
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join(" "))
    }
}

pub fn current(app: &AppHandle) -> Settings {
    app.state::<Store>().current.lock().unwrap().clone()
}

pub fn folder(app: &AppHandle) -> PathBuf {
    current(app).save_folder.unwrap_or_else(|| {
        let paths = app.path();
        paths
            .picture_dir()
            .or_else(|_| paths.home_dir().map(|home| home.join("Pictures")))
            .unwrap_or_else(|_| std::env::temp_dir())
            .join("Splice")
    })
}

fn bind(app: &AppHandle, action: Action, shortcut: &str) -> Result<(), String> {
    let store = app.state::<Store>();
    let mut bound = store.bound.lock().map_err(error)?;
    let keys = app.global_shortcut();
    if let Some(old) = bound.remove(&action) {
        let _ = keys.unregister(old.as_str());
    }
    keys.on_shortcut(shortcut, move |app, _, event| {
        if event.state == ShortcutState::Pressed {
            action.run(app);
        }
    })
    .map_err(error)?;
    bound.insert(action, shortcut.into());
    Ok(())
}

fn apply(app: &AppHandle, next: Settings) -> Result<(), String> {
    let mut next = parse(&serde_json::to_vec(&next).map_err(error)?);
    let store = app.state::<Store>();
    let mut current = store.current.lock().map_err(error)?;
    // A Settings window opened before the walkthrough ended still holds the
    // old value, and must not bring the walkthrough back.
    next.welcomed |= current.welcomed;
    let keys = Action::ALL.map(|action| action.shortcut(&next).to_string());
    for (i, a) in keys.iter().enumerate() {
        if keys[i + 1..].iter().any(|b| same_keys(a, b)) {
            return Err(
                "Capture region, Capture entire screen and Record region each need their own shortcut."
                    .into(),
            );
        }
    }
    let changed: Vec<Action> = Action::ALL
        .into_iter()
        .filter(|action| action.shortcut(&next) != action.shortcut(&current))
        .collect();
    let restore = |current: &Settings| {
        for &action in &changed {
            let _ = bind(app, action, action.shortcut(current));
        }
    };
    for &action in &changed {
        if let Err(e) = bind(app, action, action.shortcut(&next)) {
            restore(&current);
            return Err(format!(
                "That shortcut is unavailable ({e}). Another app may be using it."
            ));
        }
    }
    if let Err(e) = write(&store.file, &next) {
        restore(&current);
        return Err(format!("Splice could not save its settings ({e})."));
    }
    *current = next;
    Ok(())
}

pub fn file_name() -> String {
    jiff::ZonedDateTime::now()
        .strftime("Splice %Y-%m-%d at %H.%M.%S.png")
        .to_string()
}
pub fn recording_name() -> String {
    jiff::ZonedDateTime::now()
        .strftime("Splice %Y-%m-%d at %H.%M.%S.gif")
        .to_string()
}

/// Two captures in the same second must not overwrite one another.
pub fn unused_path(folder: &Path, name: &str) -> PathBuf {
    let path = folder.join(name);
    if !path.exists() {
        return path;
    }
    let (stem, extension) = name
        .rsplit_once('.')
        .map_or((name, String::new()), |(stem, extension)| {
            (stem, format!(".{extension}"))
        });
    (2..)
        .map(|n| folder.join(format!("{stem} ({n}){extension}")))
        .find(|candidate| !candidate.exists())
        .unwrap()
}

/// Writes a capture into the screenshot folder when automatic saving is on.
/// `existing` is the file an earlier call returned for the same capture, which
/// is replaced so the folder holds the finished image. A failure is shown to
/// the person and never loses the capture itself.
pub fn keep(app: &AppHandle, png: &[u8], existing: Option<PathBuf>) -> Option<PathBuf> {
    if existing.is_none() && !current(app).auto_save {
        return None;
    }
    let write = || {
        let path = match existing {
            Some(path) => path,
            None => {
                let folder = folder(app);
                std::fs::create_dir_all(&folder)?;
                unused_path(&folder, &file_name())
            }
        };
        std::fs::write(&path, png).map(|_| path)
    };
    match write() {
        Ok(path) => Some(path),
        Err(e) => {
            app.dialog()
                .message(format!(
                    "Splice could not save this screenshot automatically ({e}). Check the screenshot folder in Settings."
                ))
                .title("Splice")
                .show(|_| {});
            None
        }
    }
}

pub fn open(app: &AppHandle) -> Result<(), String> {
    let window = match app.get_webview_window(CHOOSE_SHORTCUTS[0]) {
        Some(window) => window,
        None => crate::window(app, CHOOSE_SHORTCUTS[0], "settings.html")
            .title("Splice Settings")
            .inner_size(640., 780.)
            .min_inner_size(420., 360.)
            .center()
            .build()
            .map_err(error)?,
    };
    let _ = window.unminimize();
    window.show().map_err(error)?;
    window.set_focus().map_err(error)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    settings: Settings,
    /// The folder in effect, whether chosen or the default.
    folder: String,
    region_active: bool,
    screen_active: bool,
    record_active: bool,
    launch_at_login: bool,
    mac: bool,
    /// Whether the system lets Splice see the screen. Only macOS asks.
    recording_allowed: bool,
    /// How many captures Splice has taken since it started.
    captures: u64,
}
fn view(app: &AppHandle) -> View {
    let bound = app.state::<Store>().bound.lock().unwrap().clone();
    View {
        settings: current(app),
        folder: folder(app).display().to_string(),
        region_active: bound.contains_key(&Action::Region),
        screen_active: bound.contains_key(&Action::Screen),
        record_active: bound.contains_key(&Action::Record),
        launch_at_login: app.autolaunch().is_enabled().unwrap_or(false),
        mac: cfg!(target_os = "macos"),
        recording_allowed: recording_allowed(),
        captures: super::captures(),
    }
}
#[cfg(target_os = "macos")]
fn recording_allowed() -> bool {
    core_graphics::access::ScreenCaptureAccess.preflight()
}
#[cfg(not(target_os = "macos"))]
fn recording_allowed() -> bool {
    true
}
/// Marks the first-run walkthrough as finished, so it does not open again.
pub fn finish_welcome(app: &AppHandle) -> Result<(), String> {
    let mut next = current(app);
    if next.welcomed {
        return Ok(());
    }
    next.welcomed = true;
    apply(app, next)
}
/// Keeps the choice made on the recording bar for the next recording.
pub fn show_pointer(app: &AppHandle, show: bool) -> Result<(), String> {
    let mut next = current(app);
    if next.record_pointer == show {
        return Ok(());
    }
    next.record_pointer = show;
    apply(app, next)
}

#[tauri::command]
pub async fn settings_read(app: AppHandle) -> Result<View, String> {
    Ok(view(&app))
}

#[tauri::command]
pub async fn settings_write(app: AppHandle, settings: Settings) -> Result<View, String> {
    apply(&app, settings)?;
    Ok(view(&app))
}

/// While the settings window records a new shortcut, the current ones must
/// reach the window instead of starting a capture.
#[tauri::command]
pub async fn settings_recording(app: AppHandle, active: bool) -> Result<View, String> {
    let store = app.state::<Store>();
    if active {
        let old = std::mem::take(&mut *store.bound.lock().map_err(error)?);
        for shortcut in old.values() {
            let _ = app.global_shortcut().unregister(shortcut.as_str());
        }
    } else {
        rebind(&app)?;
    }
    Ok(view(&app))
}

/// Claims again every shortcut the system does not deliver to Splice now.
fn rebind(app: &AppHandle) -> Result<(), String> {
    let store = app.state::<Store>();
    let settings = current(app);
    for action in Action::ALL {
        let missing = !store.bound.lock().map_err(error)?.contains_key(&action);
        if missing {
            let _ = bind(app, action, action.shortcut(&settings));
        }
    }
    Ok(())
}

/// A window that can choose a shortcut lets go of all three while it waits
/// for the keys, and takes them back itself. Closed while it waits, it never
/// did: no shortcut worked until Splice was started again.
pub fn window_closed(app: &AppHandle, label: &str) {
    if CHOOSE_SHORTCUTS.contains(&label) {
        let app = app.clone();
        // Not on the main thread, which claiming a shortcut waits for.
        std::thread::spawn(move || {
            let _ = rebind(&app);
        });
    }
}
/// The windows that load the page with the shortcut buttons.
const CHOOSE_SHORTCUTS: [&str; 2] = ["settings", "welcome"];

#[tauri::command]
pub async fn settings_choose_folder(
    app: AppHandle,
    window: tauri::WebviewWindow,
) -> Result<View, String> {
    let mut dialog = window.dialog().file().set_title("Screenshot folder");
    let shown = folder(&app);
    if shown.is_dir() {
        dialog = dialog.set_directory(shown);
    }
    if let Some(picked) = dialog.blocking_pick_folder() {
        let mut next = current(&app);
        next.save_folder = Some(picked.into_path().map_err(error)?);
        apply(&app, next)?;
    }
    Ok(view(&app))
}

#[tauri::command]
pub async fn settings_show_folder(app: AppHandle) -> Result<(), String> {
    show_folder(&app)
}

/// Opens the screenshot folder in Finder or File Explorer, creating it first.
pub fn show_folder(app: &AppHandle) -> Result<(), String> {
    let folder = folder(app);
    std::fs::create_dir_all(&folder).map_err(error)?;
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "explorer"
    };
    std::process::Command::new(opener)
        .arg(folder)
        .spawn()
        .map_err(error)?;
    Ok(())
}

#[tauri::command]
pub async fn settings_launch_at_login(app: AppHandle, enabled: bool) -> Result<View, String> {
    let launcher = app.autolaunch();
    if enabled {
        launcher.enable().map_err(error)?;
    } else if launcher.is_enabled().unwrap_or(true) {
        launcher.disable().map_err(error)?;
    }
    Ok(view(&app))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_keep_their_defaults() {
        let settings = parse(br#"{"autoSave":true}"#);
        assert_eq!(
            settings,
            Settings {
                auto_save: true,
                ..Settings::default()
            }
        );
        assert_eq!(parse(b"not json"), Settings::default());
        assert_eq!(
            parse(br#"{"shortcut":" ","screenShortcut":"","recordShortcut":"","saveFolder":""}"#),
            Settings::default()
        );
    }

    #[test]
    fn a_value_this_version_does_not_know_costs_only_that_setting() {
        // As a later version, or a hand, may have written it.
        let settings = parse(
            br#"{"shortcut":"Control+Alt+KeyK","afterCapture":"upload","autoSave":true,"welcomed":true,"recordPointer":"no","later":1}"#,
        );
        assert_eq!(
            settings,
            Settings {
                shortcut: "Control+Alt+KeyK".into(),
                auto_save: true,
                welcomed: true,
                ..Settings::default()
            }
        );
        // A file saved by an editor that marks it as UTF-8.
        let mut marked = b"\xEF\xBB\xBF".to_vec();
        marked.extend_from_slice(br#"{"autoSave":true}"#);
        assert!(parse(&marked).auto_save);
    }

    #[test]
    fn the_settings_file_is_replaced_whole() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("Splice").join("settings.json");
        assert_eq!(load(&file), Settings::default());
        let settings = Settings {
            auto_save: true,
            ..Settings::default()
        };
        super::write(&file, &settings).unwrap();
        super::write(&file, &settings).unwrap();
        assert_eq!(load(&file), settings);
        // Nothing half-written stays beside it.
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let settings = Settings {
            shortcut: "Control+Shift+Digit4".into(),
            screen_shortcut: "Control+Shift+Digit3".into(),
            record_shortcut: "Control+Shift+Digit5".into(),
            record_pointer: false,
            save_folder: Some("shots".into()),
            auto_save: true,
            after_capture: AfterCapture::Copy,
            welcomed: true,
        };
        assert_eq!(parse(&serde_json::to_vec(&settings).unwrap()), settings);
    }

    #[test]
    fn shortcuts_match_however_they_are_spelled() {
        assert!(same_keys("Alt+Shift+KeyS", "shift+alt+s"));
        assert!(!same_keys("Alt+Shift+KeyS", "Alt+Shift+KeyF"));
        assert!(!same_keys(DEFAULT_SHORTCUT, DEFAULT_SCREEN_SHORTCUT));
        assert!(!same_keys(DEFAULT_RECORD_SHORTCUT, DEFAULT_SHORTCUT));
        assert!(!same_keys(DEFAULT_RECORD_SHORTCUT, DEFAULT_SCREEN_SHORTCUT));
    }

    #[test]
    fn captures_in_the_same_second_get_separate_files() {
        let folder = std::env::temp_dir().join(format!("splice-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let first = unused_path(&folder, "Splice shot.png");
        assert_eq!(first, folder.join("Splice shot.png"));
        std::fs::write(&first, b"1").unwrap();
        let second = unused_path(&folder, "Splice shot.png");
        assert_eq!(second, folder.join("Splice shot (2).png"));
        std::fs::write(&second, b"2").unwrap();
        assert_eq!(
            unused_path(&folder, "Splice shot.png"),
            folder.join("Splice shot (3).png")
        );
        std::fs::write(folder.join("Splice clip.gif"), b"1").unwrap();
        assert_eq!(
            unused_path(&folder, "Splice clip.gif"),
            folder.join("Splice clip (2).gif")
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
