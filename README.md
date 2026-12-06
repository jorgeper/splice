# Splice

Splice is a local, shortcut-driven screenshot prototype for Apple Silicon Macs and x64 Windows PCs. It freezes the display under the pointer, lets you drag a selection, and copies the original pixels to the clipboard.

## Try the prototype

Build on macOS 14 or later with Rust and Xcode Command Line Tools, or on Windows 11 x64 with Rust (MSVC), Visual Studio C++ Build Tools, the Windows SDK, and WebView2. For local Mac testing with an Apple Development certificate, build the signed app with the Tauri 2 CLI and launch that bundle for every test. The macOS configuration automatically signs each bundle with Apple Development. Use the same development team and bundle identifier across builds so macOS can match the existing Screen Recording approval.

```sh
cargo tauri build --debug --bundles app
open target/debug/bundle/macos/Splice.app
```

For Windows, run:

```sh
cargo run --locked
```

1. Switch to the app where you want to paste. Move the pointer to the target display.
2. On Mac press **Command + Option + Shift + S**. On Windows press **Ctrl + Alt + Shift + S**. You can also choose **Capture region** from the Splice menu-bar or tray icon.
3. Drag either direction and release. Paste into an image editor with **Command + V** or **Ctrl + V**. Escape or a zero-size selection cancels and preserves the clipboard.
4. Choose **Quit Splice** from the menu to exit.

macOS may ask for Screen Recording permission on the first capture. Grant Splice access in System Settings under Privacy & Security, then quit and reopen it. If another app owns the shortcut, capture from the menu or free the shortcut and restart Splice.

## Verify a build

Run `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked`. The crop test compares every exported pixel against a synthetic source. The capture backend uses ScreenCaptureKit on macOS and Windows.Graphics.Capture on Windows via xcap.

For the desktop check, open a 200 × 100 pixel target with distinct edge colors in an editor at one image pixel per physical screen pixel. Capture just the target, paste into a new image, and compare dimensions and all four edges. Repeat on a secondary display placed left of the primary. Check a reversed drag, Escape after starting a drag, and a second capture without restarting. Verify that the previous app regains focus and can paste immediately.

### Prototype verification so far

- Apple Silicon, macOS 27.2.1, two 2× displays. The debug app built and started. This development session lacked Screen Recording permission, so live capture, focus restoration, and clipboard paste remain to be checked.
- Windows x64. The executable cross-built on the Mac. Interactive Windows verification requires a Windows desktop.
- The overlay passed simulated forward and reverse drags, repeated capture, and cancellation at 125% and 200% display scale. These checks used a synthetic image with a simulated native bridge.
