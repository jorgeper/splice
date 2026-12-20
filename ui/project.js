import { length, locate, slice, remove, cutAnnotations, cameraBox, dragCamera, fullCrop } from "./timeline.js";
import { loadStrip, paintStrips, clipMenu } from "./tracks.js";
import { drawOn, paintMarks, layers } from "./annotations.js";

const { invoke, convertFileSrc } = window.__TAURI__.core;
const $ = id => document.getElementById(id);
const screen = $("screen");
const camera = $("camera");
const audio = $("audio");
const pip = $("pip");
const ink = $("ink");
let tool = "", selected = -1;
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
  const scale = Math.min(stage.clientWidth / project.width, stage.clientHeight / project.height);
  const w = project.width * scale, h = project.height * scale;
  Object.assign($("picture").style, { width: `${w}px`, height: `${h}px` });
  const box = cameraBox(view, w, h);
  Object.assign(pip.style, {
    width: `${box.width}px`, height: `${box.height}px`, left: `${box.x}px`, top: `${box.y}px`
  });
  Object.assign(camera.style, {
    width: `${box.full}px`, height: `${box.full * 9 / 16}px`,
    left: `${-box.full * view.crop.left / 100}px`, top: `${-box.full * 9 / 16 * view.crop.top / 100}px`
  });
  $("size").value = view.size;
}
new ResizeObserver(() => layout()).observe(document.querySelector("main"));
new ResizeObserver(() => { if (edit) paintStrips(edit.clips); }).observe($("lanes"));

function showClipMenu(event, media) {
  const actions = [
    ["Split here", split, $("split").disabled],
    ["Mark in", () => mark(true)],
    ["Mark out", () => mark(false)],
    ["Keep range", () => cut(true), $("keep").disabled],
    [$("delete").textContent, () => cut(false), $("delete").disabled]
  ];
  if (media === audio) actions.push([active.clip.muted ? "Unmute clip" : "Mute clip", () => $("mute").click()]);
  if (media === camera) actions.push([active.clip.hidden ? "Show webcam" : "Hide webcam", () => $("hide").click()]);
  actions.push(["Undo", () => $("undo").click(), !undo.length], ["Redo", () => $("redo").click(), !redo.length]);
  clipMenu(event, actions);
}

function timeline() {
  const total = duration();
  ink.hidden = !edit.annotations.length && !tool;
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
      const off = (media === audio && clip.muted) || (media === camera && clip.hidden);
      const label = document.createElement("span");
      label.textContent = `${media === screen ? "Screen" : media === audio ? "Audio" : "Webcam"} ${index + 1}${off ? " · Off" : ""}`;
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
      button.onclick = jump;
      button.oncontextmenu = event => { jump(event); showClipMenu(event, media); };
      lane.append(button);
      offset += count;
    });
    $("lanes").append(lane);
  }
  paintStrips(edit.clips);
  noteTrack();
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
  let hint = "Space: play · I / O: mark · S: split";
  if (!$("handles").hidden) hint = $("handles").classList.contains("cropping")
    ? "Drag the gold handles to crop" : "Drag to move · Drag corners to resize";
  if (tool) hint = selected >= 0 ? "Drag to move · I / O: retime · Del: remove" : "Draw for 3 seconds · I / O: set range";
  $("marks").textContent = marked() ? `In ${clock(from)} · Out ${clock(to)}` : hint;
  $("delete").textContent = marked() ? "Delete range" : "Delete clip";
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
  if (!ink.hidden) paintMarks(ink, edit.annotations, Math.min(duration() - 1, frame), edit.annotations[selected]);
}
function seek(at) {
  frame = Math.min(Math.max(0, at), duration());
  active = locate(edit.clips, frame);
  const seconds = active.source / project.fps;
  for (const media of tracks) media.currentTime = seconds;
  audio.muted = active.clip.muted;
  pip.hidden = !project.camera || active.clip.hidden;
  if (pip.hidden) selectCamera(false);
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
  chooseTool("");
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
  chooseTool("");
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
  const items = edit.annotations.map((mark, i) => ({ mark, i })).sort((a, b) => a.mark.start - b.mark.start);
  for (const { mark, i } of items) {
    let row = rows.find(row => row.end <= mark.start);
    if (!row) {
      row = { element: document.createElement("div") };
      row.element.className = "note-row";
      lane.append(row.element);
      rows.push(row);
    }
    row.end = mark.end;
    const button = document.createElement("button");
    button.style.left = `${100 * mark.start / duration()}%`;
    button.style.width = `${100 * (mark.end - mark.start) / duration()}%`;
    button.style.borderLeft = `4px solid ${mark.color}`;
    button.textContent = mark.text || { box: "Rectangle", arrow: "Arrow", pen: "Pen" }[mark.tool];
    button.title = `${button.textContent} · ${clock(mark.start)} – ${clock(mark.end)}`;
    button.dataset.index = i;
    button.onclick = () => {
      pause();
      seek(mark.start);
      chooseTool("move", i);
    };
    button.oncontextmenu = event => {
      button.click();
      const actions = [
        ["Use marked range", () => $("retime").click(), !marked()],
        ["Delete annotation", () => $("erase").click()]
      ];
      if (mark.tool === "text") actions.unshift(["Edit text", () => $("rewrite").click()]);
      clipMenu(event, actions);
    };
    row.element.append(button);
  }
}

function chooseTool(next, index = -1) {
  tool = next;
  selected = index;
  const mark = edit.annotations[index];
  $("tools").hidden = !tool;
  ink.hidden = !edit.annotations.length && !tool;
  $("annotate").setAttribute("aria-expanded", String(!!tool));
  ink.classList.toggle("drawing", !!tool);
  ink.classList.toggle("moving", !!mark);
  $("erase").hidden = $("retime").hidden = !mark;
  $("rewrite").hidden = mark?.tool !== "text";
  for (const button of document.querySelectorAll("[data-tool]")) {
    button.setAttribute("aria-pressed", String(button.dataset.tool === tool));
  }
  for (const button of $("notes").querySelectorAll("button")) {
    const isSelected = Number(button.dataset.index) === index;
    button.setAttribute("aria-pressed", String(isSelected));
    if (isSelected) button.scrollIntoView({ block: "nearest" });
  }
  if (tool) {
    pause();
    selectCamera(false);
  }
  if (mark) {
    $("color").value = mark.color;
    $("weight").value = Math.round(mark.size / weightScale());
    $("fade").checked = mark.fade;
  }
  markers();
  update();
}
const weightScale = () => Math.min(16, Math.max(1, project.width / 1000));
function storeMark(mark) {
  const annotations = [...edit.annotations];
  const i = selected < 0 ? annotations.length : selected;
  annotations[i] = mark;
  const at = frame < mark.start || frame >= mark.end ? mark.start : frame;
  change({ ...edit, annotations }, at);
  chooseTool("move", i);
}
function caption(mark) {
  const dialog = $("entry");
  $("caption").value = mark.text;
  dialog.returnValue = "";
  dialog.onclose = () => {
    const text = $("caption").value.trim();
    if (dialog.returnValue === "ok" && text) storeMark({ ...mark, text });
  };
  dialog.showModal();
  $("caption").focus();
}
function appearance() {
  return { color: $("color").value, size: Math.round(Number($("weight").value) * weightScale()), fade: $("fade").checked };
}
$("cancelText").onclick = () => $("entry").close();
$("annotate").onclick = () => chooseTool(tool ? "" : "arrow");
$("done").onclick = () => chooseTool("");
for (const button of document.querySelectorAll("[data-tool]")) button.onclick = () => chooseTool(button.dataset.tool);
for (const id of ["color", "weight", "fade"]) $(id).onchange = () => {
  if (selected >= 0) storeMark({ ...edit.annotations[selected], ...appearance() });
};
$("retime").onclick = () => {
  const [start, end] = range();
  storeMark({ ...edit.annotations[selected], start, end });
};
$("rewrite").onclick = () => caption(edit.annotations[selected]);
$("erase").onclick = () => change({ ...edit, annotations: edit.annotations.filter((_, i) => i !== selected) });

drawOn(ink, origin => {
  if (!tool || exporting) return;
  if (selected >= 0) return { ...edit.annotations[selected], moving: true };
  if (edit.annotations.length >= 32) return failed("A video can have up to 32 annotations.");
  const at = Math.min(frame, duration() - 1);
  const [start, end] = marked() ? range() : [at, Math.min(duration(), at + 3 * project.fps)];
  const mark = { tool, points: [origin], text: "", start, end, ...appearance() };
  if (tool === "text") return caption(mark);
  return mark;
}, (mark, draft) => {
  if (!mark) return update();
  if (draft) {
    const others = edit.annotations.filter((_, i) => i !== selected);
    paintMarks(ink, [...others, mark], Math.max(mark.start, Math.min(mark.end - 1, frame)), mark);
  } else {
    delete mark.moving;
    storeMark(mark);
  }
});

async function publish() {
  if (exporting) return;
  pause();
  exporting = true;
  document.querySelector("header").inert = $("editor").inert = $("picture").inert = true;
  try {
    await save();
    status("Exporting…");
    const images = await layers(edit.annotations, project.width, project.height);
    const path = await invoke("project_export", { webm: $("format").value === "webm", layers: images });
    status(path ? `Exported ${path}` : "Export canceled");
  } catch (e) {
    failed(e);
  } finally {
    document.querySelector("header").inert = $("editor").inert = $("picture").inert = exporting = false;
  }
}

function selectCamera(on) {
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
  if (!drag) return;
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
$("size").oninput = event => layout({ ...edit, size: Number(event.target.value) });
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
$("export").onclick = publish;
document.addEventListener("keydown", event => {
  if (!active || exporting || drag || event.altKey || event.target.closest("select, dialog, #clipMenu")) return;
  const key = event.key.toLowerCase();
  if (event.ctrlKey || event.metaKey) {
    if (key === "s") save();
    else if (key === "z") $(event.shiftKey ? "redo" : "undo").click();
    else if (key === "y") $("redo").click();
    else return;
  } else if (key === " " && event.target.type !== "checkbox") toggle();
  else if (key === "i" || key === "o") mark(key === "i");
  else if (key === "s") split();
  else if (key === "delete" || key === "backspace") selected >= 0 ? $("erase").click() : cut(false);
  else if (key === "escape") { chooseTool(""); selectCamera(false); clearMarks(); }
  else if (["arrowleft", "arrowright"].includes(key) && !["size","weight"].includes(event.target.id)) {
    pause();
    seek(frame + (key === "arrowleft" ? -1 : 1));
  } else return;
  event.preventDefault();
});

async function open() {
  document.body.inert = true;
  project = await invoke("project_info");
  edit = project.edit;
  ink.width = project.width;
  ink.height = project.height;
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
  for (const media of tracks) {
    loadStrip(media.id, project.frames).then(() => paintStrips(edit.clips)).catch(failed);
  }
}
open().catch(failed);
