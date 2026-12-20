import { length, locate, slice, remove } from "./timeline.js";

const { invoke, convertFileSrc } = window.__TAURI__.core;
const $ = id => document.getElementById(id);
const screen = $("screen");
const camera = $("camera");
const audio = $("audio");
const tracks = [screen];
const undo = [], redo = [];
let project, edit, active, drag;
let frame = 0, markIn = null, markOut = null;
let playing = false, exporting = false;
let saving = Promise.resolve();
let revision = 0;

function status(message, problem = false) {
  $("status").textContent = String(message);
  $("status").classList.toggle("error", problem);
}
const failed = e => status(e, true);
const duration = () => length(edit.clips);
const marked = () => markIn !== null || markOut !== null;
const range = () => [markIn ?? 0, markOut ?? duration()];
function clock(at) {
  const seconds = at / project.fps;
  return `${Math.floor(seconds / 60)}:${(seconds % 60).toFixed(2).padStart(5, "0")}`;
}

function layout() {
  if (!project) return;
  const stage = document.querySelector("main");
  const scale = Math.min(stage.clientWidth / project.width, stage.clientHeight / project.height);
  const w = project.width * scale, h = project.height * scale;
  Object.assign($("picture").style, { width: `${w}px`, height: `${h}px` });
  const width = Math.min(w, h * 16 / 9) * edit.size / 100;
  const height = width * 9 / 16;
  Object.assign(camera.style, {
    width: `${width}px`, height: `${height}px`,
    left: `${(w - width) * edit.x / 100}px`, top: `${(h - height) * edit.y / 100}px`
  });
}
new ResizeObserver(layout).observe(document.querySelector("main"));

function timeline() {
  const total = duration();
  $("seek").max = total;
  $("lanes").replaceChildren();
  for (const media of tracks) {
    const lane = document.createElement("div");
    lane.className = `lane ${media.id}`;
    let offset = 0;
    edit.clips.forEach((clip, index) => {
      const button = document.createElement("button");
      const start = offset, count = clip.end - clip.start;
      const off = (media === audio && clip.muted) || (media === camera && clip.hidden);
      button.textContent = `${media === screen ? "Screen" : media === audio ? "Audio" : "Webcam"} ${index + 1}${off ? " · Off" : ""}`;
      button.title = `${button.textContent} · ${clock(count)}`;
      button.classList.toggle("off", off);
      button.style.width = `${count / total * 100}%`;
      button.onclick = () => { pause(); clearMarks(); seek(start); };
      lane.append(button);
      offset += count;
    });
    $("lanes").append(lane);
  }
  $("size").value = edit.size;
  const corner = `${edit.x},${edit.y}`;
  $("corner").value = Array.from($("corner").options).some(o => o.value === corner) ? corner : "custom";
  $("undo").disabled = !undo.length;
  $("redo").disabled = !redo.length;
  layout();
}

function markers() {
  const [from, to] = range();
  const total = duration();
  $("selection").hidden = !marked();
  $("selection").style.left = `${100 * from / total}%`;
  $("selection").style.width = `${100 * (to - from) / total}%`;
  $("marks").textContent = marked() ? `In ${clock(from)} · Out ${clock(to)}` : "Space: play · I / O: mark · S: split";
  $("delete").textContent = marked() ? "Delete range" : "Delete clip";
  $("delete").disabled = marked() ? to - from === total : edit.clips.length === 1;
  $("clear").disabled = !marked();
  $("keep").disabled = !marked() || to - from === total;
}
function clearMarks() {
  markIn = markOut = null;
  markers();
}
function mark(start) {
  pause();
  if (start) {
    markIn = Math.min(frame, duration() - 1);
    if (markOut <= markIn) markOut = null;
  } else {
    markOut = Math.max(1, frame);
    if (markIn >= markOut) markIn = null;
  }
  markers();
}

function update() {
  $("time").textContent = `${clock(frame)} / ${clock(duration())}`;
  $("seek").value = frame;
  $("head").style.left = `${100 * frame / duration()}%`;
  $("split").disabled = frame <= active.offset || frame >= active.end;
}
function seek(at) {
  frame = Math.min(Math.max(0, at), duration());
  active = locate(edit.clips, frame);
  const seconds = active.source / project.fps;
  for (const media of tracks) media.currentTime = seconds;
  audio.muted = active.clip.muted;
  camera.hidden = !project.camera || active.clip.hidden;
  $("mute").checked = active.clip.muted;
  $("hide").checked = active.clip.hidden;
  $("clip").textContent = `Clip ${active.index + 1} of ${edit.clips.length}`;
  for (const lane of $("lanes").children) {
    Array.from(lane.children).forEach((button, i) => button.classList.toggle("current", i === active.index));
  }
  update();
  markers();
}
function pause() {
  playing = false;
  for (const media of tracks) media.pause();
  $("play").textContent = "Play";
}
function tick() {
  if (!playing) return;
  const source = Math.floor(screen.currentTime * project.fps);
  if (!screen.seeking && (screen.ended || source >= active.clip.end)) {
    if (active.end >= duration()) {
      pause();
      seek(duration());
      return;
    }
    seek(active.end);
  } else if (!screen.seeking) {
    frame = active.offset + Math.max(0, source - active.clip.start);
    for (const media of tracks) {
      if (media !== screen && !media.seeking && !media.ended && Math.abs(media.currentTime - screen.currentTime) > 0.1) {
        media.currentTime = screen.currentTime;
      }
    }
    update();
  }
  requestAnimationFrame(tick);
}
function toggle() {
  if (playing) return pause();
  if (frame >= duration()) seek(0);
  playing = true;
  $("play").textContent = "Pause";
  for (const media of tracks) {
    media.play().catch(e => {
      if (playing && e.name !== "AbortError") { pause(); failed(e); }
    });
  }
  requestAnimationFrame(tick);
}

// Serialize atomic saves so an older edit can't finish after a newer one.
function save() {
  const snapshot = structuredClone(edit);
  const id = ++revision;
  status("Saving…");
  const pending = saving.then(() => invoke("project_save", { edit: snapshot }));
  saving = pending.then(() => {
    if (revision === id) status("Project saved");
  }, e => failed(`Changes not saved: ${e}`));
  return pending;
}
function apply(next, at) {
  pause();
  edit = next;
  timeline();
  clearMarks();
  seek(at);
  save();
}
function change(next, at = frame) {
  if (exporting) return;
  if (next.clips.length > 256) return failed("A project can contain up to 256 clips.");
  if (!next.clips.length || JSON.stringify(edit) === JSON.stringify(next)) return;
  undo.push({ edit, frame });
  if (undo.length > 100) undo.shift();
  redo.length = 0;
  apply(next, at);
}
function history(from, to) {
  if (!from.length || exporting) return;
  to.push({ edit, frame });
  const previous = from.pop();
  apply(previous.edit, previous.frame);
}
function split() {
  if ($("split").disabled) return;
  change({ ...edit, clips: remove(edit.clips, frame, frame) });
}
function cut(keep) {
  if ($(keep ? "keep" : "delete").disabled) return;
  const [from, to] = marked() ? range() : [active.offset, active.end];
  const clips = (keep ? slice : remove)(edit.clips, from, to);
  change({ ...edit, clips }, keep ? 0 : from);
}
function clipOption(key, value) {
  const next = structuredClone(edit);
  next.clips[active.index][key] = value;
  change(next);
}
async function publish() {
  if (exporting) return;
  pause();
  exporting = true;
  document.querySelector("header").inert = $("editor").inert = true;
  try {
    await save();
    status("Exporting…");
    const path = await invoke("project_export", { webm: $("format").value === "webm" });
    status(path ? `Exported ${path}` : "Export canceled");
  } catch (e) {
    failed(e);
  } finally {
    document.querySelector("header").inert = $("editor").inert = exporting = false;
  }
}

camera.onpointerdown = event => {
  if (exporting || event.button !== 0) return;
  pause();
  drag = { edit, x: event.clientX, y: event.clientY };
  camera.setPointerCapture(event.pointerId);
};
camera.onpointermove = event => {
  if (!drag) return;
  const percent = n => Math.max(0, Math.min(100, Math.round(n)));
  const x = percent(drag.edit.x + 100 * (event.clientX - drag.x) / (screen.clientWidth - camera.clientWidth));
  const y = percent(drag.edit.y + 100 * (event.clientY - drag.y) / (screen.clientHeight - camera.clientHeight));
  edit = { ...edit, x, y };
  layout();
};
camera.onlostpointercapture = () => {
  if (!drag) return;
  const next = edit;
  edit = drag.edit;
  drag = null;
  change(next);
};
$("corner").onchange = event => {
  const [x, y] = event.target.value.split(",").map(Number);
  change({ ...edit, x, y });
};
$("size").oninput = event => {
  const original = edit;
  edit = { ...edit, size: Number(event.target.value) };
  layout();
  edit = original;
};
$("size").onchange = event => change({ ...edit, size: Number(event.target.value) });
$("mute").onchange = event => clipOption("muted", event.target.checked);
$("hide").onchange = event => clipOption("hidden", event.target.checked);
$("seek").oninput = event => { pause(); seek(Number(event.target.value)); };
$("in").onclick = () => mark(true);
$("out").onclick = () => mark(false);
$("clear").onclick = clearMarks;
$("keep").onclick = () => cut(true);
$("delete").onclick = () => cut(false);
$("split").onclick = split;
$("undo").onclick = () => history(undo, redo);
$("redo").onclick = () => history(redo, undo);
$("play").onclick = screen.onclick = toggle;
$("folder").onclick = () => invoke("project_reveal").catch(failed);
$("save").onclick = () => save();
$("export").onclick = publish;
document.addEventListener("keydown", event => {
  if (!active || exporting || drag || event.altKey || event.target.closest("select")) return;
  const key = event.key.toLowerCase();
  if (event.ctrlKey || event.metaKey) {
    if (key === "s") save();
    else if (key === "z") $(event.shiftKey ? "redo" : "undo").click();
    else if (key === "y") $("redo").click();
    else return;
  } else if (key === " " && event.target.type !== "checkbox") toggle();
  else if (key === "i" || key === "o") mark(key === "i");
  else if (key === "s") split();
  else if (key === "delete" || key === "backspace") cut(false);
  else if (key === "escape") clearMarks();
  else if (["arrowleft", "arrowright"].includes(key) && event.target.id !== "size") {
    pause();
    seek(frame + (key === "arrowleft" ? -1 : 1));
  } else return;
  event.preventDefault();
});

async function open() {
  document.body.inert = true;
  project = await invoke("project_info");
  edit = project.edit;
  $("mic").hidden = !project.audio;
  $("position").hidden = $("webcam").hidden = !project.camera;
  if (project.camera) tracks.push(camera);
  if (project.audio) tracks.push(audio);
  await Promise.all(tracks.map(media => new Promise((resolve, reject) => {
    const file = `${media.id}.${media === audio ? "m4a" : "mp4"}`;
    media.onloadedmetadata = resolve;
    media.onerror = () => {
      const message = `Unable to play ${file}: ${media.error?.message || "check the recording and media codecs"}`;
      failed(message);
      reject(new Error(message));
    };
    media.src = convertFileSrc(file, "track");
  })));
  timeline();
  seek(0);
  document.body.inert = false;
  status("Changes save automatically · Original tracks are kept");
}
open().catch(failed);
