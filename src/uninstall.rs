//! Uninstall Splice from its own menu.
//!
//! On Windows the installer registers an uninstaller, which already removes
//! the login entry and offers to delete Splice's data, so Splice starts it.
//! A Mac app has no uninstaller: Splice moves its bundle to the Trash and
//! removes what it created itself. Screenshots are never removed.

use super::{alert, error};
use std::path::{Path, PathBuf};
use tauri::AppHandle;

/// What Splice leaves in a Mac's Library: its settings, the web views' storage
/// (where the editor keeps each tool's last settings), caches and window
/// state. Only the ones that exist are listed.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn library_leftovers(home: &Path, identifier: &str) -> Vec<PathBuf> {
    let library = home.join("Library");
    [
        format!("Application Support/{identifier}"),
        format!("WebKit/{identifier}"),
        format!("Caches/{identifier}"),
        format!("HTTPStorages/{identifier}"),
        format!("Preferences/{identifier}.plist"),
        format!("Saved Application State/{identifier}.savedState"),
    ]
    .into_iter()
    .map(|relative| library.join(relative))
    .filter(|path| path.exists())
    .collect()
}

pub fn start(app: &AppHandle) {
    if let Err(message) = native::start(app) {
        alert(app, message);
    }
}

#[cfg(windows)]
mod native {
    use super::*;

    pub fn start(_app: &AppHandle) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(error)?;
        let uninstaller = exe
            .parent()
            .map(|folder| folder.join("uninstall.exe"))
            .filter(|path| path.is_file())
            .ok_or_else(|| {
                format!(
                    "This copy of Splice was not installed with the Splice installer, so there is \
                     nothing to uninstall. To remove it, quit Splice and delete {}.",
                    exe.display()
                )
            })?;
        // The uninstaller asks to close Splice once it is confirmed, so
        // cancelling it leaves Splice running.
        std::process::Command::new(uninstaller)
            .spawn()
            .map_err(error)?;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use tauri::Manager;
    use tauri_plugin_autostart::ManagerExt;
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    pub fn start(app: &AppHandle) -> Result<(), String> {
        let bundle = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.ancestors().nth(3).map(Path::to_path_buf))
            .filter(|path| path.extension().is_some_and(|ext| ext == "app"))
            .ok_or("Uninstall works on the Splice app. This copy is not an app bundle.")?;
        let folder = super::super::settings::folder(app);
        let app = app.clone();
        app.dialog()
            .message(format!(
                "Splice will move itself to the Trash and remove its settings, its login item \
                 and its Screen Recording permission.\n\nYour screenshots in {} are kept.",
                folder.display()
            ))
            .title("Uninstall Splice")
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                "Uninstall".into(),
                "Cancel".into(),
            ))
            .show({
                let app = app.clone();
                move |confirmed| {
                    if confirmed && let Err(message) = remove(&app, &bundle) {
                        alert(&app, message);
                    }
                }
            });
        Ok(())
    }

    fn remove(app: &AppHandle, bundle: &Path) -> Result<(), String> {
        // Nothing else is touched unless the app itself could go.
        trash(bundle)?;
        if app.autolaunch().is_enabled().unwrap_or(true) {
            let _ = app.autolaunch().disable();
        }
        let identifier = app.config().identifier.clone();
        let _ = std::process::Command::new("/usr/bin/tccutil")
            .args(["reset", "ScreenCapture", &identifier])
            .status();
        let home = app.path().home_dir().map_err(error)?;
        let leftovers = library_leftovers(&home, &identifier);
        // The web views write their storage again while Splice quits, so the
        // folders are removed once it has gone.
        if !leftovers.is_empty() {
            std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg("sleep 2; rm -rf -- \"$@\"")
                .arg("splice-uninstall")
                .args(&leftovers)
                .spawn()
                .map_err(error)?;
        }
        app.exit(0);
        Ok(())
    }

    /// Moves the bundle to the Trash, where Put Back can restore it.
    fn trash(bundle: &Path) -> Result<(), String> {
        use objc2::runtime::{AnyObject, Bool};
        use objc2::{class, msg_send};
        let failed = || format!("Splice could not move {} to the Trash.", bundle.display());
        let path =
            std::ffi::CString::new(bundle.to_string_lossy().into_owned()).map_err(|_| failed())?;
        // SAFETY: every receiver is checked for null, and the selectors and
        // argument types are those Foundation documents.
        let moved = unsafe {
            let path: *mut AnyObject =
                msg_send![class!(NSString), stringWithUTF8String: path.as_ptr()];
            if path.is_null() {
                return Err(failed());
            }
            let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: path];
            let files: *mut AnyObject = msg_send![class!(NSFileManager), defaultManager];
            if url.is_null() || files.is_null() {
                return Err(failed());
            }
            let moved: Bool = msg_send![
                files,
                trashItemAtURL: url,
                resultingItemURL: std::ptr::null_mut::<*mut AnyObject>(),
                error: std::ptr::null_mut::<*mut AnyObject>()
            ];
            moved
        };
        if moved.as_bool() {
            Ok(())
        } else {
            Err(failed())
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod native {
    use super::*;

    pub fn start(_app: &AppHandle) -> Result<(), String> {
        Err("Remove Splice with the tool you installed it with.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_leftovers_that_exist_are_listed() {
        let home = std::env::temp_dir().join(format!("splice-uninstall-{}", std::process::id()));
        let library = home.join("Library");
        let id = "com.example.splice";
        assert!(library_leftovers(&home, id).is_empty());

        std::fs::create_dir_all(library.join("WebKit").join(id)).unwrap();
        std::fs::create_dir_all(library.join("Preferences")).unwrap();
        std::fs::write(library.join("Preferences").join(format!("{id}.plist")), b"").unwrap();
        // Another app's folder beside Splice's is never listed.
        std::fs::create_dir_all(library.join("Caches").join("com.example.other")).unwrap();

        assert_eq!(
            library_leftovers(&home, id),
            vec![
                library.join("WebKit").join(id),
                library.join("Preferences").join(format!("{id}.plist")),
            ]
        );
        std::fs::remove_dir_all(&home).unwrap();
    }
}
