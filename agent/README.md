# Splice for local agents

Ask a local agent to edit the screenshot or video project you have open. Use a Splice build that shows **Agent** in the editor footer. Older installers lack this control. For a source build, follow [Try the prototype](../README.md#try-the-prototype).

## Install from GitHub

Give your agent this instruction, replacing Codex with Copilot CLI or Claude Code as needed.

> Get jorgeper/splice from GitHub. Read agent/README.md, install the local Splice MCP server and all three skills for Codex, and verify the server registration. Leave my media and other clients alone.

Clone the revision that matches the app or extract its source archive. From the checkout, run **one** command for the client you use. This requires Node.js 22 or newer and the client's CLI on PATH. No npm install or API key is required.

| Client | Install | Check |
| --- | --- | --- |
| [Codex](https://developers.openai.com/codex/mcp/) | `node agent/install.mjs codex` | `codex mcp get splice` |
| [GitHub Copilot CLI](https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-mcp-servers) | `node agent/install.mjs copilot` | `copilot mcp get splice` |
| [Claude Code](https://code.claude.com/docs/en/mcp) | `node agent/install.mjs claude` | `claude mcp get splice` |

The installer copies the Node stdio server to `~/.splice-mcp/server`, registers it as `splice` through the CLI and installs `splice-edit`, `splice-motion` and `splice-media` under the corresponding personal skills directory (`~/.agents/skills`, `~/.copilot/skills` or `~/.claude/skills`). Check for an existing unrelated registration named `splice` before installing. Restart the client. For updates, append `--update` to refresh the shared server and replace that client's three skills without registering again.

For another local MCP client, use `node` with the absolute path to `agent/server.mjs` as its sole argument. Keep the checkout including `ui/agent-tools.js` in place. Cloud agents on a different machine cannot connect.

## Direct the edit

1. Open a screenshot or a video project. Draw a rectangle, arrow, highlight, pen line, text or number. Select it, check **AI only** in the palette and optionally type a note. Press Enter. In a video, set its interval in the timeline. Guides appear blue in annotation mode. Crop and redaction stay output operations.
2. Choose **Agent** and **Share editor** in that window. Sharing allows processes running as your OS user to inspect source frames (including cropped or redacted areas), read notes, edit the document and start a local export. Your agent may send tool results to its model provider. Share only material appropriate for that client.
3. Ask the agent to list shared editors. Try “Read the two blue guides. Animate a yellow box from A to B over two seconds with ease out. Leave the guides alone.” Or “Follow the subject in my blue box until the next cut. Check and correct the motion before exporting.”
4. Review changes in Splice and undo as needed. Choose **Disconnect agent** or close the window to end access. The editor starts unshared next time.

AI guides are omitted from copies, PNGs and all video exports. They **remain in the editable project** along with their notes. Projects containing guides require a guide-aware Splice build to prevent accidental export by older versions. Removing all guides and restoring original media restores the older format on save.

## Edit source media

Use an updated Splice build, the updated MCP server, a local agent with shell access, and FFmpeg with FFprobe. In a video project choose **Agent**, check **Allow source video and audio editing**, then choose **Share editor**. The checkbox starts off each time. Anyone with access to your local account can now request full recordings, including deleted ranges, muted sound, hidden webcam footage and pixels behind redactions. An agent can retain its own copies.

Try asking your agent to increase the contrast slightly, add four flying bird silhouettes in the first two seconds and reduce background noise on the mic. The [media skill](skills/splice-media/SKILL.md) includes a local FFmpeg helper. The agent can also composite local assets or process the tracks with other tools. Changes preserve the source duration so existing cuts and animations line up.

The agent requests temporary copies of only the tracks it needs. It can add a new soundtrack to a silent project. Splice checks the rendered files and imports the batch as one undoable edit. A long copy or import returns pending. Check `splice_state.mediaJob` for completion. Apply, discard or disconnect to release the temporary workspace.

Use **Undo** for the last edit or **Restore original media** for all tracks. Each successful import keeps full replacement files alongside the originals, even after undo. Allow enough disk space and keep these files with the project. Projects with active replacements require a build that supports source editing.

## Tool reference

| Task | Tools |
| --- | --- |
| Find windows and inspect the current edit | `splice_list`, `splice_state`, `splice_frame` |
| Annotate and arrange layers | `splice_add`, `splice_update`, `splice_move`, `splice_reorder`, `splice_delete` |
| Estimate motion and edit animation | `splice_track`, `splice_keyframes` |
| Crop, seek, play, select, split, keep, delete ranges and set clip options | `splice_crop`, `splice_timeline`, `splice_clip` |
| Adjust gains, webcam, effects and sounds | `splice_audio`, `splice_webcam`, `splice_cue` |
| Process full-resolution video and audio | `splice_media_checkout`, `splice_media_apply`, `splice_media_discard`, `splice_media_restore` |
| Undo, redo or start a local save dialog | `splice_history`, `splice_export` |

Use the editor ID from the list and the revision from state or the last edit. Reread after conflicts or timeouts. Video edits autosave. Screenshot edits last until close. Export opens the native destination picker. Check `exportStatus` for completion. No tool uploads or publishes files.

Coordinates use full source pixels from the upper left. Frame previews show the screen and visible webcam before crop and effects. Time uses edited frames with an exclusive end. The tracker samples up to 32 frames within one clip. It matches visual texture and proposes translation keys. It can lose the subject or drift during fast movement, changes of scale or occlusion. Review the proposed movement and correct with keyframes. Splice has no identity recognition or generative face-aging model.

## Remove

Run `codex mcp remove splice`, `copilot mcp remove splice` or `claude mcp remove splice --scope user` and remove the three Splice skill folders for that client. Other clients can still use the same server. Remove `~/.splice-mcp/server` once no clients need it.
