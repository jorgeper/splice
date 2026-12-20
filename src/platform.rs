#[cfg(target_os = "macos")]
mod native {
    use super::super::Bounds;
    use core_graphics::{
        display::CGDisplay,
        event::CGEvent,
        event_source::{CGEventSource, CGEventSourceStateID},
    };
    use objc2_app_kit::{
        NSApplicationActivationOptions, NSRunningApplication, NSWindow, NSWorkspace,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    pub type Focus = i32;
    pub fn foreground() -> Option<Focus> {
        NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .map(|app| app.processIdentifier())
    }
    pub fn restore(pid: Focus) {
        if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
            #[allow(deprecated)]
            app.activateWithOptions(NSApplicationActivationOptions::empty());
        }
    }
    pub fn pointer() -> Result<(i32, i32), String> {
        let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState)
            .map_err(|_| "Cannot read pointer")?;
        let point = CGEvent::new(source)
            .map_err(|_| "Cannot locate pointer")?
            .location();
        Ok((point.x.floor() as i32, point.y.floor() as i32))
    }
    pub fn place(window: &tauri::WebviewWindow, b: Bounds) -> Result<(), String> {
        // AppKit uses bottom-left points. Quartz uses top-left points.
        let y = CGDisplay::main().bounds().size.height - f64::from(b.y) - f64::from(b.height);
        let rect = NSRect::new(
            NSPoint::new(b.x.into(), y),
            NSSize::new(b.width.into(), b.height.into()),
        );
        let ptr = window.ns_window().map_err(|e| e.to_string())?;
        // The caller dispatches placement to the GUI thread.
        let native = unsafe { &*ptr.cast::<NSWindow>() };
        native.setLevel(101);
        native.setFrame_display(rect, true);
        Ok(())
    }
    pub fn exclude_recording(_window: &tauri::WebviewWindow) -> Result<(), String> {
        // ScreenCaptureKit's recorder excludes this process's windows.
        Ok(())
    }
}

#[cfg(windows)]
mod native {
    use super::super::Bounds;
    use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::*};
    pub type Focus = usize;
    pub fn foreground() -> Option<Focus> {
        let hwnd = unsafe { GetForegroundWindow() };
        (!hwnd.is_null()).then_some(hwnd as usize)
    }
    pub fn restore(hwnd: Focus) {
        unsafe {
            SetForegroundWindow(hwnd as _);
        }
    }
    pub fn pointer() -> Result<(i32, i32), String> {
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return Err("Cannot locate pointer".into());
        }
        Ok((point.x, point.y))
    }
    pub fn place(window: &tauri::WebviewWindow, b: Bounds) -> Result<(), String> {
        let hwnd = window.hwnd().map_err(|e| e.to_string())?.0;
        let place = || unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                b.x,
                b.y,
                b.width as i32,
                b.height as i32,
                SWP_NOACTIVATE,
            )
        };
        // Moving to another monitor may resize the window during WM_DPICHANGED.
        if place() == 0 || place() == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
    pub fn exclude_recording(window: &tauri::WebviewWindow) -> Result<(), String> {
        let hwnd = window.hwnd().map_err(|e| e.to_string())?.0;
        if unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) } == 0 {
            return Err(format!(
                "Could not exclude recording controls from the clip: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
}
pub use native::*;
