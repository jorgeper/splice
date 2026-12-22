import { length, locate, slice, remove, cutAnnotations, cameraBox, dragCamera, fullCrop, dragTiming } from "./timeline.js";
import { loadStrip, paintStrips, clipMenu } from "./tracks.js";
import { readMark, saveMark, layers } from "./annotations.js";
import { prepare, offerUpload } from "./youtube.js";
import { attachVideo } from "./editor.js";

const { invoke, convertFileSrc } = window.__TAURI__.core;
const $ = id => document.getElementById(id);
const screen = $("screen");
const camera = $("camera");
const audio = $("audio");
const system = $("system");
const pip = $("pip");
const ink = $("ink");
let annotating = false, showSource = false;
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

function layout(view = edit) {
  if (!project) return;
  const stage = document.querySelector("main");
  const guide = $("cropGuide");
  guide.hidden = !showSource || !view.frameCrop;
  const crop = (showSource ? null : view.frameCrop) ?? {x:0, y:0, width:project.width, height:project.height};
  const scale = Math.min(stage.clientWidth / crop.width, stage.clientHeight / crop.height);
  const w = project.width * scale, h = project.height * scale;
  if (!guide.hidden) {
    const r = view.frameCrop;
    Object.assign(guide.style, { left: `${r.x * scale}px`, top: `${r.y * scale}px`,
      width: `${r.width * scale}px`, height: `${r.height * scale}px` });
  }
  $("frameView").classList.toggle("cropped", !showSource && !!view.frameCrop);
  Object.assign($("frameView").style, { width: `${crop.width*scale}px`, height: `${crop.height*scale}px` });
  Object.assign($("picture").style, { width: `${w}px`, height: `${h}px`, left:`${-crop.x*scale}px`, top:`${-crop.y*scale}px` });
  const box = cameraBox(view, w, h);
  Object.assign(pip.style, {
    width: `${box.width}px`, height: `${box.height}px`, left: `${box.x}px`, top: `${box.y}px`
  });
  Object.assign(camera.style, {
    width: `${box.full}px`, height: `${box.full * 9 / 16}px`,
    left: `${-box.full * view.crop.left / 100}px`, top: `${-box.full * 9 / 16 * view.crop.top / 100}px`
  });
  $("cameraSize").value = view.size;
}
new ResizeObserver(() => layout()).observe(document.querySelector("main"));
new ResizeObserver(() => { if (edit) paintStrips(edit.clips); }).observe($("lanes"));

function showClipMenu(event, media) {
  const actions = [
    ["Split here", split, $("split").disabled],
    ["Set start", () => mark(true)],
    ["Set end", () => mark(false)],
    ["Keep range", () => cut(true), $("keep").disabled],
    [$("delete").textContent, () => cut(false), $("delete").disabled]
  ];
  if (media === audio) actions.push([active.clip.muted ? "Unmute clip" : "Mute clip", () => $("mute").click()]);
  if (media === system) actions.push([active.clip.systemMuted ? "Unmute computer" : "Mute computer", () => $("muteSystem").click()]);
  if (media === camera) actions.push([active.clip.hidden ? "Show webcam" : "Hide webcam", () => $("hide").click()]);
  actions.push(["Undo", () => $("undo").click(), !undo.length], ["Redo", () => $("redo").click(), !redo.length]);
  clipMenu(event, actions);
}

function timeline() {
  const total = duration();
  ink.hidden = !edit.annotations.length && !annotating;
  $("resetFrame").hidden = !edit.frameCrop;
  $("seek").max = total;
  $("lanes").replaceChildren();
  for (const media of tracks) {
    const lane = document.createElement("div");
    lane.className = `lane ${media.id}`;
    lane.dataset.track = media.id;
    let offset = 0;
    edit.clips.forEach((clip, index) => {
      const button = document.createElement("button");
      const start = offset, count = clip.end - clip.start;
      const off = (media === audio && clip.muted) || (media === system && clip.systemMuted) || (media === camera && clip.hidden);
      const label = document.createElement("span");
      label.textContent = `${media === screen ? "Screen" : media === audio ? "Mic" : media === system ? "Computer" : "Webcam"} ${index + 1}${off ? " · Off" : ""}`;
      button.title = `${label.textContent} · ${clock(count)} · Right-click to edit`;
      button.append(document.createElement("canvas"), label);
      button.classList.toggle("off", off);
      button.style.width = `${count / total * 100}%`;
      function jump(event) {
        pause();
        const rect = button.getBoundingClientRect();
        const at = event.detail === 0 && event.type === "click" ? 0 : (event.clientX - rect.left) / rect.width;
        seek(start + Math.max(0, Math.min(count - 1, Math.floor(at * count))));
      }
      button.onclick = event => {
        jump(event);
        if (media === camera && !active.clip.hidden && $("handles").hidden) $("editCamera").click();
      };
      button.oncontextmenu = event => { jump(event); showClipMenu(event, media); };
      lane.append(button);
      offset += count;
    });
    $("lanes").append(lane);
  }
  paintStrips(edit.clips);
  noteTrack();
  editor.setLayers(edit.annotations);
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
  let hint = "Space: play · I / O: start / end · S: split";
  if (!$("handles").hidden) hint = $("handles").classList.contains("cropping")
    ? "Drag the gold handles to crop" : "Drag to move · Drag corners to resize";
  if (annotating) hint = editor.selected ? "V: move · Drag handles to resize · Del: remove" : "Draw for 3 seconds · I / O: set range";
  $("marks").textContent = marked() ? `Start ${clock(from)} · End ${clock(to)}` : hint;
  $("delete").textContent = marked() ? "Delete range" : "Delete clip";
  $("delete").title = marked() ? "Remove the highlighted section from all tracks" : "Remove this clip from all tracks";
  $("delete").disabled = marked() ? to - from === total : edit.clips.length === 1;
  $("clear").disabled = !marked();
  $("keep").disabled = !marked() || to - from === total;
  $("retime").disabled = !marked();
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
  editor.paint(Math.min(duration() - 1, frame));
}
function seek(at) {
  frame = Math.min(Math.max(0, at), duration());
  active = locate(edit.clips, frame);
  const seconds = active.source / project.fps;
  for (const media of tracks) media.currentTime = seconds;
  audio.muted = active.clip.muted;
  $("muteSystem").checked = system.muted = active.clip.systemMuted;
  pip.hidden = !project.camera || active.clip.hidden;
  if (pip.hidden || $("handles").hidden) selectCamera(false);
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
  const nextFrame = active.offset + Math.max(0, source - active.clip.start);
  if (!screen.seeking && (screen.ended || source >= active.clip.end)) {
    if (active.end >= duration()) {
      pause();
      seek(duration());
      return;
    }
    seek(active.end);
  } else if (!screen.seeking && frame !== nextFrame) {
    frame = nextFrame;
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
  selectCamera(false);
  annotate(false);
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
  const snapshot = { ...edit, annotations:edit.annotations.map(saveMark) };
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
  annotate(false);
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
  annotate(false);
  const [from, to] = marked() ? range() : [active.offset, active.end];
  const clips = (keep ? slice : remove)(edit.clips, from, to);
  const annotations = cutAnnotations(edit.annotations, from, to, keep);
  change({ ...edit, clips, annotations }, keep ? 0 : from);
}
function clipOption(key, value) {
  const next = structuredClone(edit);
  next.clips[active.index][key] = value;
  change(next);
}

function noteTrack() {
  const lane = $("notes");
  lane.hidden = !edit.annotations.length;
  lane.replaceChildren();
  // Stack only marks that overlap, so a sequence of callouts takes one row.
  const rows = [];
  const names = { box: "Rectangle", arrow: "Arrow", pen: "Pen", highlight: "Highlight", redact: "Redaction" };
  for (const mark of [...edit.annotations].sort((a, b) => a.start - b.start)) {
    let row = rows.find(row => row.end <= mark.start);
    if (!row) {
      row = { element: document.createElement("div") };
      row.element.className = "note-row";
      lane.append(row.element);
      rows.push(row);
    }
    row.end = mark.end;
    const button = document.createElement("button");
    button.style.borderLeft = `4px solid ${mark.type === "redact" ? "#000" : mark.color}`;
    button.textContent = mark.value || names[mark.type] || `Number ${mark.number}`;
    button.dataset.id = mark.id;
    for (const edge of ["start", "end"]) {
      const grip = document.createElement("span");
      grip.className = `edge ${edge}`;
      grip.dataset.edge = edge;
      button.append(grip);
    }
    function position(current) {
      button.style.left = `${100 * current.start / duration()}%`;
      button.style.width = `${100 * (current.end - current.start) / duration()}%`;
      button.title = `${button.textContent} · ${clock(current.start)} – ${clock(current.end)} · Drag to move, drag edges to trim`;
    }
    position(mark);
    button.onpointerdown = event => {
      if (event.button !== 0 || drag) return;
      pause();
      drag = { x:event.clientX, edge:event.target.dataset.edge, width:row.element.clientWidth };
      button.setPointerCapture(event.pointerId);
    };
    button.onpointermove = event => {
      if (!button.hasPointerCapture(event.pointerId) || !drag) return;
      const delta = Math.round((event.clientX - drag.x) * duration() / drag.width);
      drag.next = dragTiming(mark, drag.edge, delta, duration());
      position(drag.next);
      $("marks").textContent = `Start ${clock(drag.next.start)} · End ${clock(drag.next.end)}`;
    };
    button.onpointerup = () => {
      const next = drag?.next;
      drag = null;
      if (!next || (next.start === mark.start && next.end === mark.end)) return;
      change({ ...edit, annotations:edit.annotations.map(m => m === mark ? next : m) }, next.start);
      annotate(true, mark.id);
    };
    button.onlostpointercapture = () => { drag = null; position(mark); markers(); };
    button.onclick = () => {
      pause();
      seek(mark.start);
      annotate(true, mark.id);
    };
    button.oncontextmenu = event => {
      button.click();
      const actions = [
        ["Use marked range", () => $("retime").click(), !marked()],
        ["Delete annotation", () => $("remove").click()]
      ];
      if (mark.type === "text") actions.unshift(["Edit text", () => $("editText").click()]);
      clipMenu(event, actions);
    };
    row.element.append(button);
  }
}

function annotate(on, id = null) {
  annotating = on;
  $("tools").hidden = !on;
  ink.hidden = !edit.annotations.length && !on;
  $("annotate").setAttribute("aria-expanded", String(on));
  ink.classList.toggle("drawing", on);
  if (on) {
    pause();
    selectCamera(false);
  }
  editor.select(id);
}

const editor = attachVideo({
  error: failed,
  timing(tool) {
    const at = Math.min(frame, duration() - 1);
    const [start, end] = marked() ? range() : [at, Math.min(duration(), at + 3 * project.fps)];
    return { start, end, fade: tool !== "redact" && $("fade").checked };
  },
  commit(annotations, id) {
    const mark = annotations.find(m => m.id === id);
    const at = mark && (frame < mark.start || frame >= mark.end) ? mark.start : frame;
    change({ ...edit, annotations }, at);
  },
  crop({x,y,w,h}) {
    // Round outward to an even pixel grid for H.264 and VP9.
    const left = x - x%2, top = y - y%2;
    const frameCrop = { x:left, y:top, width:Math.ceil((x+w)/2)*2-left, height:Math.ceil((y+h)/2)*2-top };
    change({ ...edit, frameCrop });
    annotate(true);
  },
  inspect(mark, tool) {
    $("retime").hidden = !mark;
    $("fade").parentElement.hidden = ["redact","crop"].includes(mark?.type ?? tool);
    if (mark && mark.type !== "redact") $("fade").checked = mark.fade;
    for (const button of $("notes").querySelectorAll("button")) {
      const selected = Number(button.dataset.id) === mark?.id;
      button.setAttribute("aria-pressed", String(selected));
      if (selected) button.scrollIntoView({block:"nearest"});
    }
    if (edit) markers();
  }
});
$("annotate").onclick = () => annotate(!annotating);
$("done").onclick = () => annotate(false);
$("resetFrame").onclick = () => change({ ...edit, frameCrop:null });
$("fade").onchange = () => {
  if (editor.selected) editor.replace({ ...editor.selected, fade:$("fade").checked });
};
$("retime").onclick = () => {
  const [start, end] = range();
  editor.replace({ ...editor.selected, start, end });
};

$("youtube").onclick = () => {
  pause();
  annotate(false);
  selectCamera(false);
  prepare(project, edit, duration(), marked() ? range() : null, publish);
};

async function publish(format) {
  if (exporting) return;
  pause();
  annotate(false);
  selectCamera(false);
  exporting = true;
  document.querySelector("header").inert = $("editor").inert = document.querySelector("main").inert = true;
  try {
    await save();
    status("Exporting…");
    const images = await layers(edit.annotations, project.width, project.height);
    const result = await invoke("project_export", { format, layers: images });
    status(result ? `Exported ${result.file}` : "Export canceled");
    if (result && format.youtube) offerUpload(result);
  } catch (e) {
    failed(e);
  } finally {
    document.querySelector("header").inert = $("editor").inert = document.querySelector("main").inert = exporting = false;
  }
}

// A saved frame crop can leave every webcam handle outside the visible area.
$("editCamera").onclick = () => {
  if (!$("handles").hidden) return selectCamera(false);
  pause();
  annotate(false);
  if (active.clip.hidden) clipOption("hidden", false);
  showSource = true;
  selectCamera(true);
  layout();
};
function selectCamera(on) {
  if (!on && showSource) {
    showSource = false;
    layout();
  }
  $("editCamera").setAttribute("aria-pressed", String(on));
  $("editCamera").textContent = on ? "Done editing webcam" : active?.clip.hidden ? "Show & edit webcam" : "Edit webcam";
  $("handles").hidden = $("cameraTools").hidden = !on;
  if (!on) cropMode(false);
  else markers();
}
function cropMode(on) {
  $("handles").classList.toggle("cropping", on);
  $("crop").setAttribute("aria-pressed", String(on));
  $("crop").querySelector("span").textContent = on ? "Done" : "Crop";
  $("uncrop").hidden = !on;
  markers();
}
$("crop").onclick = () => cropMode(!$("handles").classList.contains("cropping"));
$("uncrop").onclick = () => change({ ...edit, crop: fullCrop });
pip.onpointerdown = event => {
  if (exporting || event.button !== 0) return;
  pause();
  selectCamera(true);
  drag = { x: event.clientX, y: event.clientY, handle: event.target.dataset.grip || "" };
  pip.setPointerCapture(event.pointerId);
};
pip.onpointermove = event => {
  if (!drag || !pip.hasPointerCapture(event.pointerId)) return;
  drag.next = dragCamera(edit, screen.clientWidth, screen.clientHeight, drag.handle,
    $("handles").classList.contains("cropping"), event.clientX - drag.x, event.clientY - drag.y);
  layout(drag.next);
};
pip.onpointerup = () => {
  if (drag?.next) change(drag.next);
  drag = null;
};
pip.onlostpointercapture = () => {
  drag = null;
  layout();
};
$("corner").onchange = event => {
  const [x, y] = event.target.value.split(",").map(Number);
  change({ ...edit, x, y });
};
$("cameraSize").oninput = event => layout({ ...edit, size: Number(event.target.value) });
$("cameraSize").onchange = event => change({ ...edit, size: Number(event.target.value) });
$("muteSystem").onchange = event => clipOption("systemMuted", event.target.checked);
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
$("play").onclick = toggle;
screen.onclick = () => $("handles").hidden ? toggle() : selectCamera(false);
screen.oncontextmenu = event => { pause(); showClipMenu(event, screen); };
pip.oncontextmenu = event => {
  pause();
  selectCamera(true);
  clipMenu(event, [["Crop webcam", () => cropMode(true)], ["Reset crop", () => $("uncrop").click()], ["Hide in clip", () => $("hide").click()]]);
};
$("folder").onclick = () => invoke("project_reveal").catch(failed);
$("save").onclick = () => save();
$("export").onclick = () => publish($("format").value);
document.addEventListener("keydown", event => {
  if (event.defaultPrevented || !active || exporting || drag || editor.drawing || event.altKey || event.target.closest("select, dialog, #clipMenu, #options")) return;
  const key = event.key.toLowerCase();
  if (event.ctrlKey || event.metaKey) {
    if (key === "s") save();
    else if (key === "z") $(event.shiftKey ? "redo" : "undo").click();
    else if (key === "y") $("redo").click();
    else return;
  } else if (key === " " && event.target.type !== "checkbox") toggle();
  else if (key === "i" || key === "o") mark(key === "i");
  else if (key === "s") split();
  else if (key === "delete" || key === "backspace") editor.selected ? $("remove").click() : cut(false);
  else if (key === "escape") { annotate(false); selectCamera(false); clearMarks(); }
  else if (["arrowleft", "arrowright"].includes(key) && event.target.id !== "cameraSize") {
    pause();
    seek(frame + (key === "arrowleft" ? -1 : 1));
  } else return;
  event.preventDefault();
});

async function open() {
  document.body.inert = true;
  project = await invoke("project_info");
  // Start YouTube export in the recorded orientation, including on reopen.
  const short = project.width * 16 === project.height * 9;
  if (short) $("aspect").value = "short";
  if (short || project.width * 9 === project.height * 16) {
    const quality = short ? project.width : project.height;
    if ((short ? [720,1080] : [720,1080,1440,2160]).includes(quality)) $("quality").value = String(quality);
  }
  edit = { ...project.edit, annotations:project.edit.annotations.map(readMark) };
  ink.width = project.width;
  ink.height = project.height;
  $("playback").hidden = !project.system;
  $("mic").hidden = !project.audio;
  $("editCamera").hidden = $("position").hidden = $("webcam").hidden = !project.camera;
  if (project.camera) tracks.push(camera);
  if (project.audio) tracks.push(audio);
  if (project.system) tracks.push(system);
  await Promise.all(tracks.map(media => new Promise((resolve, reject) => {
    const file = `${media.id}.${media === audio || media === system ? "m4a" : "mp4"}`;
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
  for (const media of tracks) {
    loadStrip(media.id, project.frames).then(() => paintStrips(edit.clips)).catch(failed);
  }
}
open().catch(failed);
