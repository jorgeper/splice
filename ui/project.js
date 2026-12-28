import { activeTracks, mediaOperation, recordings } from "./media.js";
import { trackGuide } from "./tracking.js";
import { connectAgent } from "./agent.js";
import { checkRange, editVideo, inFrame } from "./agent-edit.js";
import { length, locate, remove, cameraBox, dragCamera, fullCrop, dragTiming, frameTime } from "./timeline.js";
import { loadStrip, paintStrips, clipMenu } from "./tracks.js";
import { timelineView } from "./timeline-view.js";
import { curves, keyAt, retime } from "./motion.js";
import { mixer, sounds, samples } from "./sounds.js";
import { effects, previewEffects, sampleTracks, composite } from "./effects.js";
import { readMark, saveMark, layers, asset } from "./annotations.js";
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
let annotating = false, showSource = false, preparing = false;
const tracks = [screen];
const undo = [], redo = [];
let project, edit, active, drag;
let frame = 0, markIn = null, markOut = null;
let playing = false, exporting = false;
let saving = Promise.resolve();
let revision = 0, exportStatus = "idle";
const mix = mixer({micGain:audio,systemGain:system});
const renderEffects = previewEffects($("transition"),screen,camera,ink,paintEffects);
function paintEffects() {
  if (active) renderEffects(project,edit,Math.min(frame,duration()-1),annotating || !$("handles").hidden,failed);
}
screen.addEventListener("seeked",paintEffects);
camera.addEventListener("seeked",paintEffects);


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
  for (const name of ["micGain","systemGain"]) setGain(name,edit[name]);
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
        if (selectedFx) closeFx();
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
    if (media === screen) {
      const fx = document.createElement("div");
      fx.id = "effects";
      $("lanes").append(fx);
    }
  }
  paintStrips(edit.clips);
  for (const track of ["annotations","sounds","effects"]) noteTrack(track);
  drawRuler();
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
  if (!$("fxTools").hidden) hint = selectedFx ? "Drag to move · Drag edges to trim · Del: remove" : "Add at playhead or mark a range with I / O";
  if (annotating) hint = editor.selected ? "V: move · Drag handles to resize · Del: remove" : "Draw for 3 seconds · I / O: set range";
  if (annotating && editor.selected?.keys?.length) hint = "Move or resize at a new time to add a keyframe";
  $("marks").textContent = marked() ? `Start ${clock(from)} · End ${clock(to)}` : hint;
  $("delete").textContent = marked() ? "Delete range" : "Delete clip";
  $("delete").title = marked() ? "Remove the highlighted section from all tracks" : "Remove this clip from all tracks";
  $("delete").disabled = marked() ? to - from === total : edit.clips.length === 1;
  $("clear").disabled = !marked();
  $("keep").disabled = !marked() || to - from === total;
  $("retime").disabled = $("useRange").disabled = !marked();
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
  paintEffects();
  if (playing) mix.sync(edit.sounds,frame,project.fps);
  const x = $("head").offsetLeft, port = $("scroll");
  if (x < port.scrollLeft || x > port.scrollLeft + port.clientWidth - 12) {
    port.scrollLeft = x-port.clientWidth*.2;
  }
}
function seek(at) {
  frame = Math.min(Math.max(0, at), duration());
  active = locate(edit.clips, frame);
  const seconds = frameTime(active.source, project.fps);
  for (const media of tracks) media.currentTime = seconds;
  audio.muted = active.clip.muted;
  $("muteSystem").checked = system.muted = active.clip.systemMuted;
  pip.hidden = !project.camera || active.clip.hidden;
  if (pip.hidden || $("handles").hidden) selectCamera(false);
  $("mute").checked = active.clip.muted;
  $("hide").checked = active.clip.hidden;
  $("clip").textContent = `Clip ${active.index + 1} of ${edit.clips.length}`;
  for (const lane of $("lanes").querySelectorAll(".lane")) {
    Array.from(lane.children).forEach((button, i) => button.classList.toggle("current", i === active.index));
  }
  update();
  markers();
}
function pause() {
  playing = false;
  mix.stop();
  for (const media of tracks) media.pause();
  $("play").textContent = "Play";
  syncDrawing();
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
  if (frame >= duration()) seek(0);
  mix.start();
  for (const name of ["micGain","systemGain"]) setGain(name,edit[name]);
  playing = true;
  syncDrawing();
  update();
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
  closeFx();
  const switched = next.media!==edit.media;
  edit = next;
  const loaded = switched ? syncSources() : null;
  timeline();
  clearMarks();
  seek(at);
  const saved = save();
  if (!switched) return saved;
  const ready = Promise.all([saved,loaded]).then(refreshStrips);
  ready.catch(failed);
  return ready;
}
function change(next, at = frame) {
  if (exporting) return;
  if (next.effects.length > 64 || next.sounds.length > 64) return failed("Use up to 64 video and 64 sound effects.");
  if (next.annotations.some(m => m.keys?.length > 128)) return failed("Use up to 128 keyframes per annotation.");
  if (next.effects.some(e => e.kind === "dissolve" && (!e.start || next.effects.some(other =>
    other !== e && other.kind === "dissolve" && other.start < e.end && e.start < other.end)))) {
    return failed("Crossfades need a preceding frame and cannot overlap each other.");
  }
  if (next.clips.length > 256) return failed("A project can contain up to 256 clips.");
  if (!inFrame(next.annotations, project)) return failed("Keep annotations inside the frame.");
  if (!next.clips.length || JSON.stringify(edit) === JSON.stringify(next)) return;
  undo.push({ edit, frame });
  if (undo.length > 100) undo.shift();
  redo.length = 0;
  return apply(next, at);
}
function history(from, to) {
  if (!from.length || exporting) return;
  to.push({ edit, frame });
  const previous = from.pop();
  return apply(previous.edit, previous.frame);
}
function split() {
  if ($("split").disabled) return;
  change({ ...edit, clips: remove(edit.clips, frame, frame) });
}
function cut(keep) {
  if ($(keep ? "keep" : "delete").disabled) return;
  const [from, to] = marked() ? range() : [active.offset, active.end];
  const next = editVideo(edit,"timeline",{start:from,end:to,action:keep?"keep":"delete"},project);
  change(next,keep ? 0 : from);
}
function clipOption(key, value) {
  const next = {...edit, clips:edit.clips.map(c=>({...c}))};
  next.clips[active.index][key] = value;
  change(next);
}

function revealRow(button) {
  const port = $("scroll");
  const row = button.parentElement;
  const top = row.offsetTop;
  if (top < port.scrollTop) port.scrollTop = top;
  else if (top + row.offsetHeight > port.scrollTop + port.clientHeight) {
    port.scrollTop = top + row.offsetHeight - port.clientHeight;
  }
}

function noteTrack(track) {
  const notes = track === "annotations";
  const lane = $(notes ? "notes" : track);
  lane.hidden = !edit[track].length;
  lane.replaceChildren();
  // Stack only marks that overlap, so a sequence of callouts takes one row.
  const rows = [];
  const names = { box: "Rectangle", arrow: "Arrow", pen: "Pen", highlight: "Highlight", redact: "Redaction" };
  for (const mark of [...edit[track]].sort((a, b) => a.start - b.start)) {
    let row = rows.find(row => row.end <= mark.start);
    if (!row) {
      row = { element: document.createElement("div") };
      row.element.className = "note-row";
      lane.append(row.element);
      rows.push(row);
    }
    row.end = mark.end;
    const button = document.createElement("button");
    if (notes) button.style.borderLeft = `4px solid ${mark.type === "redact" ? "#000" : mark.color}`;
    button.textContent = mark.value || names[mark.type] || `Number ${mark.number}`;
    if (mark.aiOnly) {
      button.style.borderLeftColor = "#69bdff";
      button.style.background = "#1253a1";
      button.textContent = "AI / " + (mark.guideNote || button.textContent);
    }
    if (notes) button.dataset.id = mark.id;
    else {
      button.textContent = track === "sounds" ? "♫ " + sounds[mark.kind][0] : "FX · " + effects[mark.kind];
      button.dataset.index = edit[track].indexOf(mark);
    }
    for (const key of mark.keys ?? []) {
      const diamond = document.createElement("i");
      diamond.textContent = "◆";
      diamond.dataset.at = key.at;
      diamond.style.left = (100*(key.at-mark.start)/(mark.end-mark.start))+"%";
      diamond.title = curves[key.ease]+" · "+clock(key.at);
      button.append(diamond);
    }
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
      if (event.button !== 0 || drag || event.target.dataset.at) return;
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
      const updated = retime(mark,next,project.width,project.height);
      change({ ...edit, [track]:edit[track].map(m => m === mark ? updated : m) }, next.start);
      if (notes) annotate(true, mark.id);
      else if (edit[track].includes(updated)) openFx(track,updated);
    };
    button.onlostpointercapture = () => { drag = null; position(mark); markers(); };
    button.onclick = event => {
      pause();
      const rect = button.getBoundingClientRect();
      const at = event.target.dataset.at ?? (event.detail ? mark.start+Math.floor((event.clientX-rect.left)/rect.width*(mark.end-mark.start)) : mark.start);
      seek(Math.min(mark.end-1,Math.max(mark.start,Number(at))));
      if (notes) annotate(true,mark.id);
      else openFx(track,mark);
    };
    button.oncontextmenu = event => {
      button.click();
      if (!notes) return clipMenu(event,[
        ["Use marked range",()=>$("useRange").click(),!marked()],
        ["Remove effect",()=>$("removeFx").click()]
      ]);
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

// The toolbar stays open until explicitly closed. Temporarily give the
// picture to playback, effects or the webcam without resetting the tool.
function syncDrawing() {
  const enabled = !$("tools").hidden && !playing && !exporting && !preparing
    && $("handles").hidden && $("fxTools").hidden;
  if (enabled === annotating) return;
  annotating = enabled;
  ink.hidden = !edit.annotations.length && !enabled;
  editor.setEditing(enabled);
  paintEffects();
}

function resumeDrawing() {
  pause();
  closeFx();
  selectCamera(false);
}

function annotate(on, id = null) {
  $("tools").hidden = !on;
  $("annotate").setAttribute("aria-expanded", String(on));
  if (on) resumeDrawing();
  syncDrawing();
  editor.select(id);
  paintEffects();
}

// A tool click can take over from a preview without another Annotate click.
$("tools").addEventListener("click", event => {
  if (!annotating && !event.target.closest("#done")) resumeDrawing();
}, true);

const editor = attachVideo({
  error: failed,
  key: addKey,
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
    inspectMotion(mark);
    $("fade").parentElement.hidden = ["redact","crop"].includes(mark?.type ?? tool);
    if (mark && mark.type !== "redact") $("fade").checked = mark.fade;
    for (const button of $("notes").querySelectorAll("button")) {
      const selected = Number(button.dataset.id) === mark?.id;
      button.setAttribute("aria-pressed", String(selected));
      if (selected) revealRow(button);
    }
    if (edit) markers();
  }
});
$("annotate").onclick = () => annotate($("tools").hidden);
$("done").onclick = () => annotate(false);
$("resetFrame").onclick = () => change({ ...edit, frameCrop:null });
$("fade").onchange = () => {
  if (editor.selected) editor.replace({ ...editor.selected, fade:$("fade").checked });
};
$("retime").onclick = () => {
  const [start, end] = range();
  const mark = edit.annotations.find(m=>m.id===editor.selected.id);
  replaceMark(retime(mark,{start,end},project.width,project.height,true),start);
};

$("youtube").onclick = () => {
  pause();
  preparing = true;
  selectCamera(false);
  $("prepare").addEventListener("close", () => {
    preparing = false;
    syncDrawing();
  }, {once:true});
  prepare(project, edit, duration(), marked() ? range() : null, publish);
};

async function publish(format) {
  if (exporting) return;
  pause();
  exporting = true;
  exportStatus = "pending";
  selectCamera(false);
  document.querySelector("header").inert = $("editor").inert = document.querySelector("main").inert = true;
  try {
    await save();
    status("Exporting…");
    const images = await layers(edit.annotations, project.width, project.height, status);
    if (format !== "gif") {
      for (const [i,cue] of edit.sounds.entries()) await asset(32+i,false,new Uint8Array(samples(cue.kind).buffer));
    }
    status("Exporting…");
    const result = await invoke("project_export", { format, layers: images });
    exportStatus = result ? "saved" : "canceled";
    status(result ? `Exported ${result.file}` : "Export canceled");
    if (result && format.youtube) offerUpload(result);
  } catch (e) {
    exportStatus = "failed";
    failed(e);
  } finally {
    await invoke("project_asset",new Uint8Array()).catch(failed);
    document.querySelector("header").inert = $("editor").inert = document.querySelector("main").inert = exporting = false;
    syncDrawing();
  }
}

// A saved frame crop can leave every webcam handle outside the visible area.
$("editCamera").onclick = () => {
  if (!$("handles").hidden) return selectCamera(false);
  pause();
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
  syncDrawing();
  paintEffects();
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
  else if (key === "delete" || key === "backspace") editor.selected ? $("remove").click() : selectedFx ? $("removeFx").click() : cut(false);
  else if (key === "escape") {
    if (!$("fxTools").hidden) closeFx();
    else if (!$("handles").hidden) selectCamera(false);
    else annotate(false);
    clearMarks();
  }
  else if (["arrowleft", "arrowright"].includes(key) && (event.target.type !== "range" || event.target.id === "seek")) {
    pause();
    seek(frame + (key === "arrowleft" ? -1 : 1));
  } else return;
  event.preventDefault();
});

const drawRuler = timelineView(() => edit ? duration() : 0,clock,at => { pause(); seek(at); },()=>frame);

function setGain(name,value) {
  $(name).value = value;
  $(name+"Value").textContent = value+"%";
  mix.volume(name,value);
}
for (const name of ["micGain","systemGain"]) {
  $(name).oninput = event => setGain(name,event.target.valueAsNumber);
  $(name).onchange = event => {
    const value = event.target.valueAsNumber;
    if (value === edit[name]) return;
    // Keep playback and the current range intact while balancing tracks.
    undo.push({edit,frame});
    if (undo.length > 100) undo.shift();
    redo.length = 0;
    edit = {...edit,[name]:value};
    $("undo").disabled = false;
    $("redo").disabled = true;
    save();
  };
}

for (const [value,label] of Object.entries(curves)) $("curve").add(new Option(label,value));
function inspectMotion(mark) {
  $("motion").hidden = !mark;
  if (!mark) return;
  const key = mark.keys?.find(k=>k.at===frame);
  $("key").disabled = $("curve").disabled = frame < mark.start || frame >= mark.end;
  $("key").textContent = key ? "◆ Remove key" : "◇ Keyframe";
  $("key").title = key ? "Remove this keyframe" : "Add a keyframe here. Move forward and edit to animate.";
  const fade = $("curve").querySelector('[value="fade"]');
  fade.disabled = mark.type === "redact";
  if (key) $("curve").value = key.ease;
  if (fade.disabled && $("curve").value === "fade") $("curve").value = "linear";
}
function replaceMark(mark,at=frame) {
  change({...edit,annotations:edit.annotations.map(m=>m.id===mark.id ? mark : m)},at);
}
function addKey(mark) {
  if (frame < mark.start || frame >= mark.end) return failed("Move inside the annotation to edit a keyframe.");
  const keys = keyAt(mark,frame,$("curve").value);
  replaceMark({...mark,keys});
  editor.select(mark.id);
}
$("key").onclick = () => {
  const mark = editor.selected;
  const keys = mark.keys?.filter(k=>k.at!==frame);
  if (keys && keys.length !== mark.keys.length) replaceMark({...mark,keys,opacity:1});
  else addKey(mark);
};
$("curve").onchange = () => addKey(editor.selected);

let fxTrack, selectedFx;
function closeFx() {
  selectedFx = null;
  $("fxTools").hidden = true;
  syncDrawing();
  for (const name of ["effects","sounds"]) {
    $(name+"Button").setAttribute("aria-expanded","false");
    $(name)?.querySelectorAll("button").forEach(b => b.removeAttribute("aria-pressed"));
  }
}
function openFx(track,item=null) {
  pause();
  selectCamera(false);
  closeFx();
  fxTrack = track;
  selectedFx = item;
  const sound = track === "sounds";
  $(track+"Button").setAttribute("aria-expanded","true");
  $("fxTitle").textContent = sound ? "Sound" : "Video effect";
  $("kind").replaceChildren();
  for (const [kind,label] of Object.entries(sound ? sounds : effects)) {
    const option = new Option(sound ? label[0] : label,kind);
    if (kind === "follow" && !project.cursor.length) {
      option.disabled = true;
      option.textContent += " · No pointer data";
    }
    $("kind").add(option);
  }
  $("fxTools").hidden = false;
  syncDrawing();
  $("listen").hidden = !sound;
  $("removeFx").hidden = $("useRange").hidden = !item;
  $("insert").textContent = item ? "New…" : "Add";
  if (item) {
    $("kind").value = item.kind;
    const button = $(track).querySelector('[data-index="'+edit[track].indexOf(item)+'"]');
    button.setAttribute("aria-pressed","true");
    revealRow(button);
  }
  amountControls(item?.amount);
  markers();
}
function amountControls(value) {
  const sound = fxTrack === "sounds";
  const zoom = ["zoom","follow"].includes($("kind").value);
  $("amountLabel").textContent = sound ? "Volume" : zoom ? "Zoom" : "Strength";
  $("amount").min = zoom ? 110 : 0;
  $("amount").max = sound ? 200 : zoom ? 400 : 100;
  $("amount").value = value ?? (sound ? 70 : zoom ? 180 : 100);
  $("amountValue").textContent = $("amount").value+"%";
}
function updateFx(timing={}) {
  const item = {...selectedFx,...timing,kind:$("kind").value,amount:$("amount").valueAsNumber};
  const items = edit[fxTrack].map(e=>e===selectedFx ? item : e);
  change({...edit,[fxTrack]:items},timing.start ?? frame);
  if (edit[fxTrack].includes(item)) openFx(fxTrack,item);
  else if (selectedFx) openFx(fxTrack,selectedFx);
}
for (const track of ["effects","sounds"]) {
  $(track+"Button").onclick = () => !$("fxTools").hidden && fxTrack === track ? closeFx() : openFx(track);
}
$("kind").onchange = () => { amountControls(); if (selectedFx) updateFx(); };
$("amount").oninput = () => { $("amountValue").textContent = $("amount").value+"%"; };
$("amount").onchange = () => { if (selectedFx) updateFx(); };
$("closeFx").onclick = () => { closeFx(); markers(); };
$("listen").onclick = () => mix.play($("kind").value,$("amount").valueAsNumber);
$("insert").onclick = () => {
  if (selectedFx) return openFx(fxTrack);
  const kind = $("kind").value;
  const sound = fxTrack === "sounds";
  const seconds = sound ? sounds[kind][1] : kind === "dissolve" ? .5 : 2;
  let start = Math.min(frame,duration()-1);
  if (!marked() && kind === "dissolve") {
    if (edit.clips.length < 2) return failed("First split the video or mark a range after a cut.");
    start = active.offset || active.end;
  }
  const end = Math.min(duration(),start+Math.round(seconds*project.fps));
  const [a,b] = marked() ? range() : [start,end];
  const item = {kind,start:a,end:b,amount:$("amount").valueAsNumber};
  change({...edit,[fxTrack]:[...edit[fxTrack],item]},a);
  if (edit[fxTrack].includes(item)) openFx(fxTrack,item);
};
$("removeFx").onclick = () => change({...edit,[fxTrack]:edit[fxTrack].filter(e=>e!==selectedFx)});
$("useRange").onclick = () => { const [start,end] = range(); updateFx({start,end}); };

function agentChange(next,at) {
  if (JSON.stringify(edit)===JSON.stringify(next)) return;
  const snapshot = {...project,edit:{...next,annotations:next.annotations.map(saveMark)}};
  if (new Blob([JSON.stringify(snapshot)]).size>4*1024*1024) throw Error("Project too large. Use fewer keys or points.");
  const pending = change(next,at);
  if (!pending) throw Error($("status").textContent);
  return pending;
}

$("restoreMedia").onclick = () => change({...edit,media:{}});

// A quick undo can replace a source before its metadata event arrives.
const pendingSources = new Map();
function syncSources() {
  const ids = activeTracks(project,edit.media);
  $("playback").hidden = !ids.includes("system");
  $("mic").hidden = !ids.includes("audio");
  $("restoreMedia").hidden = !Object.keys(edit.media ?? {}).length;
  for (const media of tracks) {
    if (ids.includes(media.id)) continue;
    pendingSources.get(media)?.();
    media.removeAttribute("src");
    media.load();
  }
  tracks.splice(0,tracks.length,...ids.map($));
  return Promise.all(tracks.map(media=>{
    const original = recordings[media.id];
    const file = edit.media?.[original] ?? original;
    const url = convertFileSrc(file,"track");
    if (media.getAttribute("src")===url) return;
    pendingSources.get(media)?.();
    return new Promise((resolve,reject)=>{
      const finish = error=>{
        pendingSources.delete(media);
        media.onloadedmetadata = null;
        if (error) reject(error);
        else resolve();
      };
      pendingSources.set(media,finish);
      media.onloadedmetadata = ()=>{
        if (active) media.currentTime = frameTime(active.source, project.fps);
        finish();
      };
      media.onerror = ()=>{
        const message = "Unable to play "+file+": "+(media.error?.message || "check media codecs");
        failed(message);
        finish(Error(message));
      };
      if (media===audio || media===system) media.crossOrigin = "anonymous";
      media.src = url;
    });
  }));
}

function refreshStrips() {
  for (const media of tracks) {
    loadStrip(media.id, project.frames).then(() => paintStrips(edit.clips)).catch(failed);
  }
}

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
  $("editCamera").hidden = $("position").hidden = $("webcam").hidden = !project.camera;
  await syncSources();
  timeline();
  seek(0);
  document.body.inert = false;
  connectAgent({
    state:()=>({...edit,revision,frame,playing,exportStatus,selectedId:editor.selected?.id,
      selection:marked()?range():null,undo:!!undo.length,redo:!!redo.length,
      width:project.width,height:project.height,duration:duration(),fps:project.fps,
      sourceFrames:project.frames,audio:tracks.includes(audio),system:tracks.includes(system),
      camera:project.camera,pointer:!!project.cursor.length}),
    media:mediaOperation,
    async process(operation,session) {
      await saving;
      if (this.session!==session) throw Error("Disconnected.");
      return invoke("project_media",{operation});
    },
    switchMedia:media=>agentChange({...edit,media}),
    busy:()=>exporting || preparing || drag || editor.drawing || document.querySelector("dialog[open]"),
    error:failed, nextId:editor.nextId,
    history:action=>action==="undo" ? history(undo,redo) : history(redo,undo),
    export:publish,
    crop:rect=>agentChange({...edit,frameCrop:rect??null}),
    commit({layers,id,at}) {
      const result = agentChange({...edit,annotations:layers},at);
      if (id) annotate(true,id);
      return result;
    },
    track(args) {
      const snapshot = edit, session = this.session;
      const deadline = performance.now()+22000;
      return trackGuide({...project,duration:duration()},snapshot,args,async (ctx,at)=>{
        if (performance.now()>deadline) throw Error("Try fewer samples.");
        if (snapshot!==edit || session!==this.session) throw Error("Editor changed. Read state again.");
        await this.paint(ctx,at,"none");
      });
    },
    async paint(ctx,at,overlays) {
      const snapshot = edit;
      const [video,cam] = await sampleTracks(project,snapshot,at,screen,camera);
      try {
        if (video.readyState<2 || (cam && cam.readyState<2)) throw Error("Frame not decoded.");
        composite(ctx,project,snapshot,at,video,cam,null,overlays);
      } finally {
        for (const track of [video,cam]) if (track) {
          track.removeAttribute("src");
          track.load();
        }
      }
    },
    video(op,args) {
      if (op==="timeline") {
        switch (args.action) {
          case "play": if (!playing) toggle(); return;
          case "pause": return pause();
          case "seek":
            if (!(args.at<=duration())) throw Error("Expected at within duration.");
            pause(); return seek(args.at);
          case "select":
            checkRange(args,duration());
            pause();
            markIn = args.start;
            markOut = args.end;
            return markers();
          case "clear": return clearMarks();
        }
      }
      const next = editVideo(edit,op,args,{...project,sounds,effects,audio:tracks.includes(audio),system:tracks.includes(system)});
      return agentChange(next,args.action==="keep" ? 0 : args.start ?? args.at);
    }
  });
  status("Changes save automatically · Original tracks are kept");
  refreshStrips();
}
open().catch(failed);
