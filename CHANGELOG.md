# Changelog

What changed for the people who use Splice, newest first.

## Unreleased

### Added

- Open an image that is already a file in the screenshot editor on Windows: right-click it in Explorer and choose **Open with**, then **Splice**, or choose **Open image…** in the Splice menu. It takes PNG, JPG, WebP, BMP and GIF, a GIF as its first frame. The file itself is never changed, and no copy lands in the screenshot folder. The installer adds Splice to Open with and leaves your default apps as they are.
- Copy just part of a screenshot: choose **Select area to copy** in the editor, drag over the part, and copy. The picture itself is not cropped, and the file in the screenshot folder stays whole.

### Changed

- **Copy** in the screenshot editor leaves it open, so you can go on marking up and copy again. The new **Copy and close** (Command/Ctrl + Shift + C) does what Copy image did: it copies, closes the editor and goes back to the app before it. With automatic saving on, each copy of the whole picture replaces the same file in the screenshot folder.
- Starting Splice on Windows while it already runs no longer starts a second one with a second tray icon.

### Fixed

- Video recorded on Windows is smooth. At 60 fps a recording of a fast display repeated about three frames a second and jumped once a second. Now each frame of the video is a new picture of the screen, evenly spaced, also on a display that stands beside one with another refresh rate, and while the mouse pointer moves over what is moving.
- The mouse pointer moves in every frame of a video recorded on Windows. Over a screen that did not change it stood still in every second or third frame.
- A video recording that cannot start, because the webcam or FFmpeg cannot be opened, no longer leaves an empty Video folder among your recordings.
- A settings file with one value this version of Splice does not know, as a later version may write, no longer resets your shortcuts, folder and every other setting. The file is also replaced in one step, so a crash while saving cannot empty it.
- Editing a long video project is quicker. With the pointer tracked, each edit of an hour's recording took over a second to save and read back. It takes a few thousandths of one now.
- Restore original media works in an open video project whose replaced track was deleted from its folder. Every save failed until then.
- Show project opens the project's folder on Windows, with the project file selected. It opened Documents.
- Quitting Splice while an editor is shared with an agent ends the share. The copies of your recordings that the agent worked on stayed in the temp folder.
- An animated GIF exported from a 60 fps video project plays at the right speed in browsers and chat apps. It played about three times too slow and stuttered. The GIF has 30 frames a second, the most a GIF can show evenly.
- A replacement video from an agent whose pixels are not square is refused, with what to change. It was accepted, and then showed letterboxed in the preview and stretched in exports.
- Signing in to Google for a YouTube upload no longer times out when the browser's answer arrives a moment late.
- After a YouTube upload the dialog shows the visibility YouTube gave the video. It showed "undefined".
- Alt+F4 while choosing an area cancels the selection, as Escape does. It made Splice quit, or left it in the tray unable to capture or record until it was restarted.
- F5, Ctrl+R and the right-click menu no longer reload a Splice window on Windows. In the screenshot editor a reload threw away the capture and every mark on it.
- Closing Settings or the walkthrough while a shortcut button waits for keys no longer leaves all three shortcuts off until Splice is restarted. On a Mac, clicking elsewhere ends the wait.
- In the screenshot editor Delete, Backspace and V work after the Width slider, the colour, a checkbox or a menu of the palette was used, and Escape cancels a stroke. They did nothing until a toolbar button was clicked.
- A note typed for an AI guide is kept when you go on drawing or click another mark without pressing Enter. It was lost, or landed on the guide clicked next.
- Ctrl+Z, Ctrl+C and Ctrl+S typed in the Number field of the screenshot editor act on the field. Ctrl+Z removed the step itself, and Ctrl+C copied the image and closed the editor.
- With the Share dialog of an editor open, Delete, Ctrl+Z and Ctrl+S no longer act on the picture behind it.
- The crop rectangle shows while you drag it, on a light or large screenshot too. It was a thin white line.
- Resizing a pen stroke with an arrowhead near the edge of a video can no longer push it out of the frame. The project then said "Changes not saved", and no later edit was saved either.
- The preview of a video project shows the frame the playhead is on. At 30 and 60 fps it showed the frame before for every third position, so a Split or a cut landed one frame from the picture you chose.
- Setting up an agent with `node agent/install.mjs` works on a Windows that is set to run no PowerShell scripts, as it comes, when the agent's command was installed by npm. It stopped with "running scripts is disabled".
- An export onto a file that is open in a player is kept, under the next free name beside it, and Splice says so. After the whole encode it failed with "Access is denied" and the export was thrown away.
- A change in Settings no longer undoes a setting changed elsewhere while the window was open, such as the pointer switch on the recording bar or a shortcut chosen in the walkthrough.
- An agent whose call to a shared editor takes longer than 45 seconds is told the editor is busy. It was told the editor had disconnected, though it was still shared.
- Settings, the walkthrough and the editors open inside the screen on a small or scaled display, such as 1080p at 150 %. They opened with the title bar above the screen and the lower buttons under the taskbar.
- If Splice ends unexpectedly while it records a webcam with "Show webcam beside Stop" off, the webcam stops too. It went on recording until FFmpeg was ended by hand.

## 0.3.0-alpha.6 - 2026-12-21

### Added

- Optionally let an agent edit full video and audio tracks, add a soundtrack or composite effects. Undo a batch or restore the original recordings at any time.
- Share one screenshot or video editor with a local agent to edit marks, animate motion, cut clips and prepare exports. Draw blue AI-only guides with notes that stay out of copied images and finished videos.

- Drag the video setup panel out of the way and monitor microphone and computer levels separately beside Stop.
- Zoom and scroll the timeline, balance microphone and computer volume during playback, and add 20 original sound effects.
- Animate video annotations with keyframes and 12 motion options. Add timed fades, crossfades, color effects and adjustable zoom that follows the recorded pointer.

- Frame a YouTube video or Short before recording. Move or resize the guide, then choose Arrange windows to position your app inside it.
- Optionally sign in to Google and upload a prepared MP4 to YouTube. Review the file, audience and visibility first. Uploads default to private.
- Export a high-quality MP4 at source size or prepare YouTube videos up to 4K and vertical Shorts up to 1080p. Preview the crop and export just a marked range without changing the project.
- Use Test in apps to play a video or change windows while a floating audio meter stays visible. Done returns to the same recording setup.
- Use Find sound to locate active playback, or choose the playback device or mixer input to record alongside your microphone. Test the computer audio level before recording and watch for silence on the recording bar. Each audio track has a separate waveform and mute control for each clip.

### Changed

- Keep the video annotation toolbar open through playback, cuts and other edits until you close it.

- Video records at 30 fps by default. Choose 60 fps for motion or 20 fps for lighter capture. Frame timing now accounts for the time spent capturing the next frame.

### Fixed

- Keep Windows screen recordings moving from start to finish on high-refresh displays, including selected regions.
- Use Edit webcam to move, resize or crop a webcam again after reopening a project, even if the video crop put it outside the preview.

## 0.3.0-alpha.5 - 2026-12-20

### Added

- Record a screen, region or window as a video project with optional microphone and webcam tracks. Cut clips, mute audio, position the camera and export MP4, WebM or a silent animated GIF, then reopen the project to make more changes. Video projects require FFmpeg.
- Test the selected microphone with a live level meter or preview the webcam before recording. On Windows, devices with a colon in their name now work in the recorder.
- Watch your webcam in the movable recording bar and keep the selected region outlined with the rest of the screen dimmed. Both guides are optional and stay out of your recording.
- Find cuts with video thumbnails and an audio waveform, right-click clips to edit, and drag handles to resize or crop the webcam. Set start and end points to keep or delete a section.
- Use the screenshot tools on video, including highlights, numbers and solid redactions. Resize annotations in the preview and drag them on the timeline to change when they appear and how long they last.

### Changed

- The screen dims and shows which capture mode is ready: Screenshot, Animated GIF or Video project. The recording bar keeps the region dimensions on one line.

## 0.3.0-alpha.4 - 2026-12-19

### Added

- Record part of the screen as an animated GIF. Press Command/Ctrl + Option/Alt + Shift + R (you can change it in Settings) or choose Record region… in the Splice menu, drag over the area, and choose Record. The mouse pointer shows in the recording unless you switch it off on that bar or in Settings. Stop with the small bar beside the area, the same shortcut, or the menu. The recording opens in a window like the screenshot editor, where you can play it, save it, show it in its folder, or copy it to paste into a chat.

## 0.3.0-alpha.2 - 2026-12-06

### Changed

- Splice has a new icon, a bar of pink soap, in the Dock, Finder, the Start menu, the installer and the menu bar or tray. At small sizes it drops the word so the bar still reads.

## 0.3.0-alpha.1 - 2026-12-06

### Added

- The first time Splice starts, a short walkthrough explains how it works and sets it up: the Screen Recording permission on a Mac, your capture shortcuts, saving, and a first capture to try. Skip it at any step, or open it again from Settings.

- Install Splice from a release: a Windows installer that adds Splice to the Start menu and to Installed apps, and a Mac disk image. Uninstall Splice… in the menu removes Splice and its settings, and always keeps your screenshots.

- Draw a freehand arrow with the pen. The palette's Ends menu puts an arrowhead on one or both ends of a pen stroke, and Line makes the stroke dashed or dotted with any brush.

- Rectangles and arrows can use the pen's brushes. Choose Ink, Calligraphy, Fountain pen or Pencil in the palette to give a shape a hand-drawn line, before or after drawing it. Fineliner keeps the plain line and the arrow shapes.

- Capture the whole display under the pointer with Capture entire screen in the Splice menu or its own shortcut (Command/Ctrl + Option/Alt + Shift + F), which you can change in Settings. It opens the editor or copies straight to the clipboard, and saves automatically, just like a region capture.

- Copy last image in the Splice menu puts the most recent screenshot back on the clipboard, including your annotations once you have copied or saved it from the editor. Open screenshot folder opens the folder your screenshots are saved to.

- The Splice menu has a Settings window. Change the capture shortcut, copy each capture straight to the clipboard instead of opening the editor, save every screenshot automatically to a folder you choose (a Splice folder in Pictures by default), and open Splice at login.

### Changed

- Text throughout Splice is one size smaller, so the editor's toolbar, palette and status line take less room.

- A drawing tool now always draws, even when the stroke starts on an existing annotation, so handwriting and touching shapes no longer grab the earlier mark. Use the pointer tool (V) or Alt-click to select and move an annotation. The handles of the annotation you just drew still work.

## 0.2.0 - 2026-12-06

### Changed

- Choose Ink, Calligraphy, Fountain pen, Pencil, or Fineliner and switch smoothing on or off for any brush, even after drawing.
- Each annotation tool remembers its last appearance settings across captures and app restarts.

## 0.1.0 - 2026-12-05

### Changed

- Selecting an annotation opens a floating palette over the canvas. It fades when a drawing gesture crosses it and returns to full opacity when the pointer leaves or the gesture ends. Arrows now default to a thin-to-wide taper, with block and classic shapes and a live width slider.

- The annotation editor uses Tofu’s light and dark themes and a compact icon toolbar. Open the palette to change annotation color and size.

### Added

- Select, move, restyle, reorder or delete individual annotations before export. Arrows have draggable ends, editable line patterns and single or double arrowheads. Text and numbered markers can be edited after placement.

- Each region opens in its own editor. Add arrows, rectangles, freehand marks, highlights, text, numbered steps, and opaque redactions. Crop or undo edits, then copy the finished image or save a PNG.

- Capture a region of one display with a global shortcut and copy it to the clipboard on macOS and Windows. The development build uses optimized capture and image processing for high-resolution displays.

### Fixed

- The Mac development bundle now uses a consistent signing identity by default across rebuilds. Capture lets ScreenCaptureKit handle permission requests directly. Splice leaves the system permission prompt visible and puts retry guidance in its menu.
- Region selection suppresses the Mac web view’s native drag highlight and clears any selection left over from the previous capture.
- The capture overlay uses a transparent background while its frozen frame is being painted, reducing white flashes.
