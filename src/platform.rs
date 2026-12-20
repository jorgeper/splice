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
    /// ScreenCaptureKit draws the pointer into recordings itself.
    #[derive(Default)]
    pub struct PointerSampler {}
    impl PointerSampler {
        pub fn sample(&mut self) -> Option<crate::recording::Pointer> {
            None
        }
    }
    pub const RECORDER_DRAWS_POINTER: bool = true;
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

    /// Windows.Graphics.Capture leaves the pointer out, so recordings draw it themselves.
    pub const RECORDER_DRAWS_POINTER: bool = false;
    /// Reads the pointer's picture and place. Its picture is kept until the
    /// pointer changes shape, since a frame arrives ten times a second.
    #[derive(Default)]
    pub struct PointerSampler {
        shape: Option<(usize, std::sync::Arc<image::RgbaImage>, (i32, i32))>,
    }
    impl PointerSampler {
        pub fn sample(&mut self) -> Option<crate::recording::Pointer> {
            let mut info = CURSORINFO {
                cbSize: std::mem::size_of::<CURSORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetCursorInfo(&mut info) } == 0
                || info.flags & CURSOR_SHOWING == 0
                || info.hCursor.is_null()
            {
                return None;
            }
            let handle = info.hCursor as usize;
            if self
                .shape
                .as_ref()
                .is_none_or(|(shape, ..)| *shape != handle)
            {
                let (image, hotspot) = unsafe { draw_cursor(info.hCursor)? };
                self.shape = Some((handle, std::sync::Arc::new(image), hotspot));
            }
            let (_, image, (hx, hy)) = self.shape.as_ref()?;
            Some(crate::recording::Pointer {
                image: image.clone(),
                x: info.ptScreenPos.x - hx,
                y: info.ptScreenPos.y - hy,
            })
        }
    }

    /// Draws a cursor once on black and once on white. Where the two agree the
    /// cursor is opaque; how far they differ is how see-through it is.
    unsafe fn draw_cursor(cursor: HCURSOR) -> Option<(image::RgbaImage, (i32, i32))> {
        use windows_sys::Win32::Graphics::Gdi::*;
        unsafe {
            let mut icon = ICONINFO::default();
            if GetIconInfo(cursor, &mut icon) == 0 {
                return None;
            }
            let size = |bitmap: HBITMAP| {
                let mut info: BITMAP = std::mem::zeroed();
                let read = GetObjectW(
                    bitmap,
                    std::mem::size_of::<BITMAP>() as i32,
                    (&mut info as *mut BITMAP).cast(),
                );
                (read != 0).then_some((info.bmWidth, info.bmHeight))
            };
            // A black-and-white cursor keeps its AND and XOR masks one above the other.
            let dimensions = if icon.hbmColor.is_null() {
                size(icon.hbmMask).map(|(w, h)| (w, h / 2))
            } else {
                size(icon.hbmColor)
            };
            for bitmap in [icon.hbmMask, icon.hbmColor] {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
            }
            let (width, height) = dimensions.filter(|&(w, h)| w > 0 && h > 0)?;
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            let header = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let info = BITMAPINFO {
                bmiHeader: header,
                ..std::mem::zeroed()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                dc,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let previous = SelectObject(dc, bitmap);
            let length = (width * height * 4) as usize;
            let drawn = |background: u8| {
                std::ptr::write_bytes(bits.cast::<u8>(), background, length);
                let ok = DrawIconEx(
                    dc,
                    0,
                    0,
                    cursor,
                    width,
                    height,
                    0,
                    std::ptr::null_mut(),
                    DI_NORMAL,
                ) != 0;
                GdiFlush();
                ok.then(|| std::slice::from_raw_parts(bits.cast::<u8>(), length).to_vec())
            };
            let on_black = drawn(0);
            let on_white = drawn(255);
            SelectObject(dc, previous);
            DeleteObject(bitmap);
            DeleteDC(dc);
            let image = crate::recording::pointer_from_backgrounds(
                width as u32,
                height as u32,
                &on_black?,
                &on_white?,
            );
            Some((image, (icon.xHotspot as i32, icon.yHotspot as i32)))
        }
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
