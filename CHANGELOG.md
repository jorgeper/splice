# Changelog

What changed for the people who use Splice, newest first.

## Unreleased

### Added

- Capture a region of one display with a global shortcut and copy it to the clipboard on macOS and Windows. The development build uses optimized capture and image processing for high-resolution displays.

### Fixed

- The Mac development bundle now uses a consistent signing identity by default across rebuilds. Capture lets ScreenCaptureKit handle permission requests directly. Splice leaves the system permission prompt visible and puts retry guidance in its menu.
- Region selection suppresses the Mac web view’s native drag highlight and clears any selection left over from the previous capture.
- The capture overlay uses a transparent background while its frozen frame is being painted, reducing white flashes.
