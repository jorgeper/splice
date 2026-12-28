# Splice

Splice is a local, shortcut-driven screenshot prototype for Apple Silicon Macs and x64 Windows PCs. It freezes the display under the pointer, opens the selected region in an annotation editor, and copies or saves the finished image. It also records quick GIFs and editable video projects.

[GitHub Releases](https://github.com/jorgeper/splice/releases) · [All version tags](https://github.com/jorgeper/splice/tags) · [Newest release (v0.3.0-alpha.1)](https://github.com/jorgeper/splice/releases/tag/v0.3.0-alpha.1) · [Latest stable release (v0.2.0)](https://github.com/jorgeper/splice/releases/tag/v0.2.0)

## Install

Download the newest release from [GitHub Releases](https://github.com/jorgeper/splice/releases). The newest is [v0.3.0-alpha.1](https://github.com/jorgeper/splice/releases/tag/v0.3.0-alpha.1), an alpha: the first release with installers.

| System | File |
| --- | --- |
| Windows (x64) | `Splice_<version>_x64-setup.exe` |
| Mac (Apple Silicon) | `Splice_<version>_aarch64.dmg` |

- **Windows:** run the installer. It installs Splice for your user only, with no administrator prompt, and adds it to the Start menu. The installer is not signed yet, so SmartScreen may stop it: choose **More info**, then **Run anyway**.
- **Mac:** open the disk image and drag Splice to Applications. Then see the first launch below.

### First launch on a Mac

Splice is not signed with a Developer ID or notarized yet, so macOS blocks the first open of a downloaded copy. Depending on your macOS version, the message says Apple could not verify that Splice is free of malware, or even that Splice is damaged and can't be opened. Neither means the download is broken. Choose **Done** or **Cancel**, not Move to Trash, then clear the quarantine flag in Terminal:

```sh
xattr -dr com.apple.quarantine /Applications/Splice.app
```

Then open Splice again. When your macOS offers it, **Open Anyway** in System Settings under Privacy & Security works too. This is needed once for each download.

Splice asks for Screen Recording on the first capture. Each new version asks again, because each build is signed differently.

The first time Splice starts, a walkthrough explains how it works and sets it up: the Screen Recording permission on a Mac, the capture shortcuts, what happens after a capture and where screenshots are saved, and a first capture to try. Skip it at any step, and open it again from **Settings…** under General.

To remove Splice, choose **Uninstall Splice…** from its menu. On Windows that starts the uninstaller, which is also in **Settings › Apps › Installed apps** and can delete Splice's settings too. On a Mac, Splice moves itself to the Trash and removes its settings, its login item and its Screen Recording permission. Your screenshots are always kept.

## Edit with an agent

[Install the Splice MCP server and skills](agent/README.md) for Codex, GitHub Copilot CLI or Claude Code. Share individual editors and use blue **AI only** guides to show the agent where to work. In video projects you can also enable source editing for effects, compositing and audio cleanup.

## Try the prototype

To build Splice from source, install Bun and run `bun install --frozen-lockfile` in the checkout first. Cargo bundles Tofu v0.8.0, its fonts, and toolbar icons into the app for offline use.

Build on macOS 14 or later with Rust and Xcode Command Line Tools, or on Windows 11 x64 with Rust (MSVC), Visual Studio C++ Build Tools, the Windows SDK, and WebView2. For local Mac testing with an Apple Development certificate, build the signed app with the Tauri 2 CLI and launch that bundle for every test. The macOS configuration automatically signs each bundle with Apple Development. Use the same development team and bundle identifier across builds so macOS can match the existing Screen Recording approval.

```sh
cargo tauri build --debug --bundles app
open target/debug/bundle/macos/Splice.app
```

For Windows, run:

```sh
cargo run --locked
```

1. Switch to the app where you want to paste. Move the pointer to the target display. When choosing an area, the screen dims and a label shows **Screenshot**, **Animated GIF** or **Video project**. Drag to see the selected area at normal brightness.
2. On Mac press **Command + Option + Shift + S**. On Windows press **Ctrl + Alt + Shift + S**. You can also choose **Capture region** from the Splice menu-bar or tray icon. To capture the whole display under the pointer without dragging, press **Command + Option + Shift + F** on Mac or **Ctrl + Alt + Shift + F** on Windows, or choose **Capture entire screen**.
3. Drag either direction and release to open a separate editor for the selection. Escape or a zero-size selection cancels. Add arrows, rectangles, pen strokes, highlights, text, numbered markers, or solid redactions. A drawing tool always draws, even on top of an existing mark. The mark you just drew stays selected, so you can drag its handles or restyle it. To select another mark, switch to the pointer tool (V) and click it. Drag the mark to move it, drag its handles to reshape it, and use the floating palette that opens automatically to edit its properties or stacking order. The arrow shape menu offers Tapered, Block, and Classic. The Brush menu gives a rectangle or an arrow the line of a pen brush: Ink, Calligraphy, Fountain pen, or Pencil. Fineliner is the plain line. For a freehand arrow, draw with the pen and choose Single or Double in its Ends menu. Line makes a pen stroke dashed or dotted. Drag Width for a live preview. While drawing or moving a mark, drag through the palette to see the image underneath. Double-click text to rewrite it. Option/Alt-click selects a mark with any tool and cycles overlapping marks. Shift-drag with a drawing tool starts a new mark on top of a handle. Delete removes the selected mark. Crop trims the export. Undo and Redo work across all tools. To copy only part of the picture, choose **Select area to copy** and drag over it. The area stays while you use other tools. Click with that tool or press Escape to clear it.
4. Choose **Copy** (Command/Ctrl + C) to put the marked-up image on the clipboard and keep editing, or **Copy and close** (Command/Ctrl + Shift + C) to copy it, close the editor and go back to the previous app. With an area selected, both copy just that area, and the screenshot folder keeps the whole picture. **Save PNG** (Command/Ctrl + S) always saves the whole picture and leaves the editor open. Closing the editor discards its edits.
5. Choose **Copy last image** from the menu to put the most recent screenshot back on the clipboard, with your annotations if you copied or saved it from the editor. **Open screenshot folder** opens the folder automatic saving writes to.
6. Choose **Settings…** from the menu to change any capture shortcut, skip the editor and copy each capture straight to the clipboard, save every screenshot automatically, pick the screenshot folder (by default a Splice folder in Pictures), or open Splice at login. Changes apply at once.
7. Choose **Quit Splice** from the menu to exit, or **Uninstall Splice…** to remove it.

### Mark up an image file

On Windows, right-click a PNG, JPG, WebP, BMP or GIF file and choose **Open with**, then **Splice**, or choose **Open image…** in the Splice menu and pick one or more. It opens in the screenshot editor, in the Splice that is running, or Splice starts. A GIF opens as its first frame. Splice never changes the file: **Save PNG** starts in its folder with a free name, and refuses to write over it. An opened file is not a capture, so no copy goes to the screenshot folder, also when automatic saving is on.

The installer offers Splice for these types and takes none over. To open one of them in Splice by double-clicking, choose Splice as its default in Windows. A copy started with `cargo run` is not in the Open with menu. Give it the file instead: `cargo run --locked -- picture.png`.

A build uses the settings, web profile and single running copy of the installed Splice. To try one beside it, give it an identifier of its own when you build: set `TAURI_CONFIG` to `{"identifier":"com.example.splice.try"}`.

### Record a short GIF

1. Press **Command + Option + Shift + R** on Mac or **Ctrl + Alt + Shift + R** on Windows, or choose **Record region…** from the Splice menu. The screen freezes as for a screenshot.
2. Drag over the area to record. A bar beside it shows its size, a pointer button, **Cancel** and **Record**. The pointer button (or P) chooses whether the mouse pointer shows in the recording; Splice remembers the choice, and **Show the pointer in recordings** in Settings sets it too. Drag again to choose another area. Escape cancels.
3. Choose **Record** (or press Enter). The screen comes back to life, and a small bar beside the area shows a timer and **Stop**. If **Outline region** is checked, the area stays outlined and the rest of the display dims. Neither the guide nor the bar appears in the recording.
4. Choose **Stop**, press the shortcut again, or choose **Stop recording** from the menu. The recording opens in its own window, like a screenshot opens in the editor.
5. Play or pause it with the button in the toolbar, the one on the recording, or Space. **Save GIF** (Command/Ctrl + S) saves it, and **Show in folder** then shows the file. **Copy GIF** (Command/Ctrl + C) puts the GIF file on the clipboard and goes back to the previous app, ready to paste into a chat or an email. Closing the window throws away a recording that was not saved.

When **Save every screenshot automatically** is on, each GIF is saved to the screenshot folder as soon as it stops. GIFs are silent and not editable. They aim for 10 frames per second, and an area larger than 1280 pixels on its longest side is scaled down to fit. Screenshot shortcuts wait while a recording runs, so their overlay cannot end up in it.

macOS may ask for Screen Recording permission on the first capture. Grant Splice access in System Settings under Privacy & Security, then quit and reopen it. If another app owns the shortcut, capture from the menu or pick another shortcut in Settings.

### Record and edit video

Build from source as above. Video recording and project export use **FFmpeg** (not bundled). Install a build with libx264 and AAC, plus libvpx-vp9 and libopus for WebM and the palette filters for GIF. On Windows use `winget install Gyan.FFmpeg` and on Mac use `brew install ffmpeg`. Check `ffmpeg -version` in a new terminal and restart Splice. Screenshots and direct GIF recordings need no FFmpeg.

1. Choose **Record video project…** in the tray or menu bar. The default is the entire display under the pointer. Drag to select a region, or choose an open window in **Capture**. You can also use the recording shortcut and switch **GIF** to **Video project**. Window capture follows that window, without the pointer; keep it open, unminimized and the same size during the take.
   - Drag the **Video project** handle to move setup. Double-click it to reset. **Save pointer positions** stores a path inside the recorded area for Follow mouse. Turn it off to omit this data. Showing the pointer in the recording is a separate choice.
   - For YouTube, choose **Framing → YouTube video (16:9)** or **YouTube Short (9:16)**. This selects a fixed screen region, including anything that overlaps your app. Choose a size that fits your display, drag the gold frame to move it, or drag its corners to resize. The dimensions are recording pixels. You can still export at a different size.
   - Choose **Arrange windows** to move and resize your actual app inside the guide. The floating bar lets you **Adjust frame**, **Cancel**, or **Record**. Drag the bar by its label to move it. Recording begins only when you choose Record.
2. The microphone and webcam start **Off**. Choose either or both and allow access if prompted. **Test** checks the microphone level or previews the camera for ten seconds without saving media. Leave **Show webcam** checked to see yourself while recording. For a region, **Outline region** dims everything outside it without blocking clicks. Click **Record** to start. Drag the timer or live preview to move the bar. The guide and bar stay out of the recording. Under **Computer audio**, choose **Test in apps** to use your browser while the audio meter stays visible. Start playback and click **Find sound** to select the output with the strongest sustained signal and check its meter. Click **Done** to keep the device and return to setup, or press Escape in the floating bar to discard the change. The test saves no media. You can also choose a playback device or mixer input manually and click **Test**. If it stays flat, try another device. Playback capture includes all apps using that output, including notifications. Choose a separate microphone for narration only if the mix excludes your voice. On Mac, allow system audio capture and use an output-only device for playback. The recording bar shows separate levels for each enabled microphone and computer track. It flags three seconds without computer audio. Stop with the recording bar, shortcut or menu.
3. Zoom the timeline with the wheel or **−** and **+**. **Fit** shows the whole project. Shift + wheel scrolls horizontally and Alt/Option + wheel scrolls through stacked rows. Use the filmstrips and audio waveform to find an edit. **Space** plays or pauses; drag the playhead or step with the arrow keys. Right-click a track to split or delete a clip. **Set start** (I, or In) and **Set end** (O, or Out) mark the section between two playhead positions. **Delete range** removes that section; **Keep range** removes everything else. Cuts affect all tracks together. Undo and redo with the buttons or Command/Ctrl + Z and Command/Ctrl + Shift + Z.
4. Balance microphone and computer volume during playback with the two sliders. Each applies to its whole track from 0% to 200%. Mute audio or hide the webcam for the selected clip. Choose **Edit webcam** or click its timeline track to see the whole source, including any area outside a dashed video crop. Click the webcam in the preview, drag to move it or drag a white corner to resize. Choose **Crop**, drag the gold handles, then choose **Done**. **Reset** restores the full camera view. Placement and cropping apply to the whole project.
5. Choose **Annotate** to use the screenshot tools and palette, including highlights, numbers, brushes, text and solid redactions. Click a mark on its timeline row or use the pointer (V) to select it in the preview. Drag the mark to move it or its handles to resize it. Drag the middle of its timeline bar to move it earlier or later, or drag either end to change its duration. New marks last for the selection or up to three seconds from the playhead. **Use range** applies a new selection to a mark. Redactions never fade; check their timing before sharing. The toolbar's **Crop** trims the whole video, including the webcam and annotations. Choose **Done** to return to playback.
   - To animate a mark, select **◇ Keyframe**, move the playhead inside its bar, then move or resize the mark. Pick how it arrives at the new position, from Linear to Elastic. Click a diamond to revisit a key. **Remove key** deletes the current key. Without keys, edits apply to the entire mark. While editing marks or the webcam, Splice shows the picture before video effects.
   - Choose **Effects** or **Sounds**, pick a preset, adjust its strength or volume and choose **Add**. Mark a range first or add at the playhead. Drag the colored bars and their edges to reposition or trim them. Select a bar to change it or choose **New…** to add another. **Listen** auditions an original synthesized sound. A sound plays once, ending early if its bar is shorter.
   - **Follow mouse** uses saved positions and **Center zoom** works on any project. Both zoom the composed picture, including marks and webcam. Choose **Crossfade at cut** on the incoming clip to dissolve from the previous clip’s final retained frame. The cut stays in place and audio timing stays unchanged.
6. Choose **MP4** (H.264/AAC), **WebM** (VP9/Opus) or **Animated GIF** next to **Export…**. The separate export includes your cuts, webcam layout, crop, animated annotations, effects and audio mix. GIFs loop without sound and fit within 1280 pixels on the longest side. **Show project** reveals the editable file. Use **Open video project…** from the tray or menu bar and choose `project.splice` to edit and export again.

7. **MP4 · High quality** keeps the edited frame size and uses less compression. **YouTube…** makes a separate H.264 MP4 at the recorded frame rate, with 48 kHz stereo AAC when there is audio. Choose 720p, 1080p, 1440p or 4K for a 16:9 video. For a 9:16 Short choose 720p or 1080p and mark up to three minutes with **Set start** and **Set end**. **Fit** keeps the entire composition. **Fill** crops it, including the webcam and marks. Check the playhead preview and adjust **Crop position**. Neither changes the saved project. Upscaling adds pixels without restoring detail.

#### Optional YouTube upload

1. In [Google Cloud](https://console.cloud.google.com/), enable YouTube Data API v3, configure consent and add your Google account as a test user if the app is in testing. Create an OAuth client of type **Desktop app**.
2. Copy `.env.example` to **`%APPDATA%\com.jorgeper.splice\.env`** on Windows or **`~/Library/Application Support/com.jorgeper.splice/.env`** on macOS. Fill in the client ID and client secret locally. You can also set the two environment variables before starting Splice. Local recording and export need neither.
3. Review the saved file. After a YouTube export choose **Done** to keep it local, or enter the title, description, visibility and audience. **YouTube… → Upload existing MP4…** also accepts a previous export. Use **Sign in & upload** and select the intended Google account and channel in your browser. Splice requests upload access for this operation only. It keeps the access token in memory and does not save a refresh token.
4. Keep Splice open until the result appears. Check visibility and processing in YouTube Studio. [YouTube can restrict uploads from unaudited API projects to private](https://developers.google.com/youtube/v3/docs/videos/insert). If interrupted, check Studio before trying again.

Every take creates a dated folder in the screenshot folder, even if automatic screenshot saving is off. Keep `project.splice`, `screen.mp4` and any `camera.mp4`, `audio.m4a` and `system.m4a` together. Edits save automatically; undo history is per session. **The source recordings still include material you cut, muted or hid.** Share the export, not the project folder. Choose 30 fps for everyday recording, 60 fps for fast motion on capable hardware, or 20 fps for lower CPU use. Each project keeps its recorded frame rate and supports up to 256 clips and 32 annotations.

Splice processes recordings locally with the installed FFmpeg. For confidential captures, choose a local folder outside OneDrive, iCloud Drive or other synced locations in Settings, and export to an unsynced folder too. Check your system's clipboard sync settings before copying screenshots or GIFs.

## Build the installers

Pushing a version tag runs the `release` workflow, which builds the Windows installer and the Mac disk image and attaches them to that tag's GitHub release. Run the workflow by hand from the Actions tab to build both without releasing anything. To build the Windows installer locally, run `bunx @tauri-apps/cli@2 build --bundles nsis`; it is written to `target/release/bundle/nsis`.

## Verify a build

For video, run `bun test` and, with FFmpeg and FFprobe installed, `cargo test --locked -- --include-ignored`. The media tests generate synthetic tracks, check previews, cuts, audio, camera crops and annotation timing, and render all three export formats without accessing a camera or microphone.

Run `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked`. The crop test compares every exported pixel against a synthetic source. The capture backend uses ScreenCaptureKit on macOS and Windows.Graphics.Capture on Windows. For a live Windows test, play a moving pattern covering the 240 × 136 pixels at (100, 100) on the primary display. Set `SPLICE_TEST_MOTION` to the desired frame rate and run `cargo test --locked moving_region_keeps -- --ignored`. Set `SPLICE_TEST_SOUND=1` to check continuous playback audio too. The test records two seconds in a temporary folder.

For the desktop check, open a 200 × 100 pixel target with distinct edge colors in an editor at one image pixel per physical screen pixel. Capture just the target, choose **Copy**, paste into a new image, and compare dimensions and all four edges. Repeat on a secondary display placed left of the primary. Check a reversed drag, Escape after starting a drag, and a second capture without restarting. Verify that the editor stays open after **Copy**, that a second copy has the marks added since, and that **Copy and close** closes the editor and goes back to the app before it.

### Prototype verification so far

- Apple Silicon, macOS 27.2.1, two 2× displays. The signed region-capture prototype was tried on this Mac. The new editor loaded a synthetic capture in a native window and preserved its dimensions and sampled pixel.
- Windows 11 x64. Region capture, the editor's brushes, freehand arrows and selection, the installer and the first-run walkthrough were tried by hand in Windows builds.
- v0.3.0-alpha.1. The release workflow built, linted and tested both installers on GitHub's Windows and Mac runners. The disk image, Uninstall Splice and the walkthrough's permission step have not been tried on a Mac yet.
- The overlay passed simulated forward and reverse drags, repeated capture, and cancellation at 125% and 200% display scale. Editor checks also exercised every drawing tool, crop, undo/redo, and flattened PNG output for Copy and Save. The browser checks used synthetic images and a simulated native bridge.
