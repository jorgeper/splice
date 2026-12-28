import { playbackOptions } from "./playback.js";
import { frameSize, positionFrame, stretchFrame } from "./framing.js";

const { invoke, Channel } = window.__TAURI__.core;
const image = document.querySelector("#frame");
const box = document.querySelector("#selection");
const hint = document.querySelector("#recording-hint");
const captureLabel = document.querySelector("#capture-mode");
const recordingOptions = document.querySelector("#recording-options");
const toolbar = document.querySelector("#recording-toolbar");
const size = document.querySelector("#recording-size");
const record = document.querySelector("#start-recording");
const pointerButton = document.querySelector("#recording-pointer");
const format = document.querySelector("#format");
const inputs = document.querySelector("#inputs");
const source = document.querySelector("#source");
const audio = document.querySelector("#audio");
const system = document.querySelector("#system");
const soundHint = document.querySelector("#sound-hint");
const findSound = document.querySelector("#find-sound");
const testInApps = document.querySelector("#test-in-apps");
const soundPrompt = soundHint.textContent;
const testSystem = document.querySelector("#test-system");
const camera = document.querySelector("#camera");
const monitorCamera = document.querySelector("#monitor-camera");
const guide = document.querySelector("#guide");
const framing = document.querySelector("#framing");
const frameSizeSelect = document.querySelector("#frame-size");
const arrange = document.querySelector("#arrange");
let frameDrag;
const check = document.querySelector("#check");
const preview = document.querySelector("#preview");
const level = document.querySelector("#level");
const feedback = document.querySelector("#feedback");
const testAudio = document.querySelector("#test-audio");
const testCamera = document.querySelector("#test-camera");
let testing;
const storage = document.querySelector("#storage");
const guidance = storage.textContent;
let loadingInputs = false;
let generation = 0;
// idle, loading, selecting, ready, framing (dragging), arranging (click-through), finishing
let phase = "idle";
// "screenshot" finishes on release; "recording" asks before it starts.
let mode = "screenshot";
let anchor;
let chosen;
let frameUrl;

function showPointer(show) {
  pointerButton.setAttribute("aria-pressed", String(show));
  const label = show ? "Show the pointer" : "Leave the pointer out";
  pointerButton.setAttribute("aria-label", label);
  pointerButton.title = `${label} (P)`;
}
const pointerShown = () => pointerButton.getAttribute("aria-pressed") === "true";

function point(event) {
  return {
    x: Math.min(innerWidth, Math.max(0, event.clientX)),
    y: Math.min(innerHeight, Math.max(0, event.clientY))
  };
}

function clear() {
  generation++;
  image.removeAttribute("src");
  if (frameUrl) URL.revokeObjectURL(frameUrl);
  frameUrl = undefined;
  anchor = undefined;
  chosen = undefined;
  box.hidden = !document.body.classList.contains("guiding");
  hint.hidden = true;
  toolbar.hidden = true;
  phase = "idle";
}

async function finish(region = null) {
  if (phase !== "selecting" && phase !== "ready") return;
  phase = "finishing";
  try {
    await stopTest();
    await invoke("finish", { region });
  } catch (reason) {
    await invoke("report", { message: String(reason) });
  } finally {
    clear();
  }
}

// Closing the overlay, as Alt+F4 does, gives the selection up like Escape.
window.cancelCapture = () => finish();

function showHint() {
  captureLabel.textContent = mode === "screenshot" ? "Screenshot"
    : format.value === "project" ? "Video project" : "Animated GIF";
  recordingOptions.hidden = mode !== "recording" || format.value !== "gif" || !!chosen;
  hint.hidden = false;
}

window.startCapture = async (captureMode = "screenshot") => {
  if (phase !== "idle") return;
  phase = "loading";
  panelPosition = null;
  clearFrame();
  document.body.classList.remove("guiding");
  box.hidden = true;
  system.value = "";
  mode = captureMode === "movie" ? "recording" : captureMode;
  format.value = captureMode === "movie" ? "project" : "gif";
  inputs.hidden = true;
  pointerButton.hidden = false;
  loadingInputs = record.disabled = false;
  let reportingCommand = "report_capture";
  try {
    const bytes = await invoke("freeze");
    reportingCommand = "report";
    frameUrl = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
    image.src = frameUrl;
    await image.decode();
    window.getSelection()?.removeAllRanges();
    showHint();
    if (mode === "recording") {
      // The bar starts with the choice made last time.
      const view = await invoke("settings_read").catch(() => null);
      showPointer(view?.settings.recordPointer ?? true);
    }
    await invoke("reveal");
    phase = "selecting";
    if (captureMode === "movie") videoProject();
  } catch (reason) {
    await invoke("finish", { region: null }).finally(clear);
    await invoke(reportingCommand, { message: String(reason) });
  }
};

const grip = document.querySelector("#setup-grip");
let panelPosition, panelDrag;
grip.onpointerdown = event => {
  if (event.button !== 0) return;
  panelDrag = { x:event.clientX - toolbar.offsetLeft, y:event.clientY - toolbar.offsetTop };
  grip.setPointerCapture(event.pointerId);
};
grip.onpointermove = event => {
  if (!panelDrag || !grip.hasPointerCapture(event.pointerId)) return;
  panelPosition = { x:event.clientX - panelDrag.x, y:event.clientY - panelDrag.y };
  positionPanel();
};
grip.onlostpointercapture = () => { panelDrag = null; };
grip.ondblclick = () => { panelPosition = null; placeToolbar(); };
function positionPanel() {
  if (!panelPosition || toolbar.hidden || inputs.hidden) return false;
  toolbar.style.left = Math.max(0, Math.min(panelPosition.x, innerWidth - toolbar.offsetWidth)) + "px";
  toolbar.style.top = Math.max(0, Math.min(panelPosition.y, innerHeight - toolbar.offsetHeight)) + "px";
  return true;
}
new ResizeObserver(positionPanel).observe(toolbar);
window.addEventListener("resize", positionPanel);

// Beside the selection: centred below it, above it when there is no room, or inside its bottom edge.
function placeToolbar() {
  const region = chosen && !box.hidden && (chosen.width !== image.naturalWidth || chosen.height !== image.naturalHeight);
  guide.parentElement.hidden = !region;
  arrange.disabled = loadingInputs || !!testing?.finding;
  if (region || framing.value) hint.hidden = true;
  else showHint();
  monitorCamera.parentElement.hidden = !camera.value;
  const area = box.getBoundingClientRect();
  toolbar.hidden = false;
  if (positionPanel()) return;
  const width = toolbar.offsetWidth;
  const height = toolbar.offsetHeight;
  const gap = 12;
  if (framing.value) {
    // Keep the middle of the guide free even on a small laptop display.
    const right = innerWidth - area.right >= area.left;
    toolbar.style.left = (right ? Math.max(gap, innerWidth - width - gap) : gap) + "px";
    toolbar.style.top = Math.max(gap, (innerHeight - height) / 2) + "px";
    return;
  }
  const left = Math.max(gap, Math.min(area.left + (area.width - width) / 2, innerWidth - width - gap));
  const top = area.bottom + gap + height <= innerHeight - gap ? area.bottom + gap
    : area.top - gap - height >= gap ? area.top - gap - height
    : Math.max(gap, area.bottom - gap - height);
  toolbar.style.left = left + "px";
  toolbar.style.top = top + "px";
}

const display = () => ({ width:image.naturalWidth, height:image.naturalHeight });
function pixelPoint(event) {
  const { x, y } = point(event);
  return { x:Math.round(x * image.naturalWidth / innerWidth), y:Math.round(y * image.naturalHeight / innerHeight) };
}

function useRegion() {
  if (!source.querySelector("[value=region]")) source.add(new Option("Selected region", "region"));
  source.value = "region";
  pointerButton.hidden = false;
}

function showFrame(region) {
  chosen = region;
  const { width, height } = display();
  Object.assign(box.style, {
    left: `${100 * chosen.x / width}%`, top: `${100 * chosen.y / height}%`,
    width: `${100 * chosen.width / width}%`, height: `${100 * chosen.height / height}%`
  });
  box.hidden = false;
  size.textContent = `${chosen.width} × ${chosen.height}`;
  const ratio = framing.value === "short" ? "Short 9:16" : "YouTube 16:9";
  document.querySelector("#frame-label").textContent = `${ratio} · ${size.textContent}`;
}

function clearFrame() {
  framing.value = "";
  document.body.classList.remove("framed");
  document.querySelector("#size-row").hidden = arrange.parentElement.hidden = true;
  frameDrag = null;
}

function centerFrame() {
  const screen = display();
  const requested = Number(frameSizeSelect.value);
  const short = framing.value === "short";
  const inset = frameSizeSelect.value === "inset" ? 0.8 : 1;
  const size = requested
    ? { width: short ? requested : requested * 16/9, height: short ? requested * 16/9 : requested }
    : frameSize(framing.value, screen.width * inset, screen.height * inset);
  showFrame(positionFrame(size, (screen.width-size.width)/2, (screen.height-size.height)/2, screen));
  placeToolbar();
}

framing.onchange = () => {
  if (!framing.value) {
    clearFrame();
    source.value = "";
    return updateSource();
  }
  useRegion();
  document.body.classList.add("framed");
  document.querySelector("#size-row").hidden = arrange.parentElement.hidden = false;
  const short = framing.value === "short";
  const screen = display();
  const largest = frameSize(framing.value, screen.width, screen.height);
  const custom = new Option("Custom", "custom");
  custom.disabled = true;
  const inset = frameSize(framing.value, screen.width * 0.8, screen.height * 0.8);
  frameSizeSelect.replaceChildren(
    new Option(`Inset · ${inset.width} × ${inset.height}`, "inset"),
    new Option(`Fit display · ${largest.width} × ${largest.height}`, ""), custom);
  // Leave a visible border around the frame on a matching display.
  frameSizeSelect.value = largest.width > screen.width * .95 && largest.height > screen.height * .95 ? "inset" : "";
  for (const q of short ? [720, 1080] : [720, 1080, 1440, 2160]) {
    const w = short ? q : q * 16/9, h = short ? q * 16/9 : q;
    if (w <= screen.width && h <= screen.height) frameSizeSelect.add(new Option(`${q}p · ${w} × ${h}`, String(q)));
  }
  centerFrame();
};
frameSizeSelect.onchange = centerFrame;

function dragFrame(event) {
  const end = pixelPoint(event);
  const { start, origin, original, corner, move } = frameDrag;
  if (Math.hypot(end.x - origin.x, end.y - origin.y) < 4) {
    frameSizeSelect.value = frameDrag.size;
    return showFrame(original);
  }
  const region = move
    ? positionFrame(original, original.x + end.x - start.x, original.y + end.y - start.y, display())
    : stretchFrame(framing.value, start, end, display(), corner);
  if (!region) return;
  showFrame(region);
  if (!move) frameSizeSelect.value = "custom";
}

testInApps.onclick = async () => {
  if (phase !== "ready" || loadingInputs) return;
  phase = "arranging";
  try {
    await stopTest();
    document.body.classList.add("guiding", "testing-sound");
    const devices = Array.from(system.options).filter(o => o.value).map(o => [o.value, o.text]);
    const action = await invoke("arrange_windows", {
      region: chosen, sound: { selected: system.value, devices }
    });
    if (typeof action?.sound === "string") {
      system.value = action.sound;
      await system.onchange();
    }
  } catch (error) {
    check.hidden = false;
    feedback.textContent = String(error);
  } finally {
    document.body.classList.remove("guiding", "testing-sound");
    phase = "ready";
    placeToolbar();
  }
};

arrange.onclick = async () => {
  if (phase !== "ready" || loadingInputs) return;
  phase = "arranging";
  try {
    await stopTest();
    document.body.classList.add("guiding");
    const action = await invoke("arrange_windows", { region:chosen });
    phase = "ready";
    if (action === "record") return startRecording();
    document.body.classList.remove("guiding");
    if (action === "cancel") return finish();
    placeToolbar();
  } catch (error) {
    document.body.classList.remove("guiding");
    phase = "ready";
    await finish();
    await invoke("report", { message:String(error) });
  }
};

function fullScreen() {
  chosen = { x: 0, y: 0, width: image.naturalWidth, height: image.naturalHeight };
  phase = "ready";
  box.hidden = false;
  Object.assign(box.style, { left: "0", top: "0", width: "100%", height: "100%" });
  size.textContent = `${chosen.width} × ${chosen.height}`;
  placeToolbar();
}
function videoProject() {
  format.value = "project";
  fullScreen();
  loadInputs();
}
function updateSource() {
  if (source.value !== "region") clearFrame();
  const windowSelected = source.value !== "" && source.value !== "region";
  pointerButton.hidden = windowSelected;
  box.hidden = windowSelected;
  if (windowSelected) {
    size.textContent = "Window";
    placeToolbar();
  } else if (source.value === "") {
    fullScreen();
    source.querySelector("[value=region]")?.remove();
  } else {
    size.textContent = `${chosen.width} × ${chosen.height}`;
    placeToolbar();
  }
}

function soundDevices(devices, problem) {
  playbackOptions(system, devices);
  testInApps.disabled = system.disabled;
  soundHint.parentElement.hidden = false;
  findSound.hidden = !devices.some(([id]) => id.startsWith("output:"));
  soundHint.textContent = problem || (system.disabled ? "No computer audio devices found. Connect a device and reopen the recorder." : soundPrompt);
  system.title = "";
}

function testButtons() {
  findSound.disabled = !!testing;
  record.disabled = loadingInputs || !!testing?.finding;
  for (const [button, select, name] of [[testAudio, audio, "microphone"], [testSystem, system, "computer audio"], [testCamera, camera, "webcam"]]) {
    const active = testing?.select === select;
    button.disabled = !select.value || (!!testing && !active);
    button.textContent = active ? "Stop" : "Test";
    button.setAttribute("aria-label", active ? `Stop ${name} test` : `Test ${name}`);
  }
}
function hidePreview() {
  preview.hidden = level.hidden = true;
  preview.getContext("2d").clearRect(0, 0, preview.width, preview.height);
  level.value = 0;
}
async function stopTest() {
  if (!testing && check.hidden) return;
  check.hidden = true;
  hidePreview();
  if (!testing) return;
  const current = testing;
  current.stopped = true;
  await invoke("movie_test_stop");
  await current.done;
}
function testInput(select) {
  if (testing || phase !== "ready" || !select.value) return;
  const video = select === camera;
  const computer = select === system;
  const current = { select, stopped: false };
  testing = current;
  testButtons();
  check.hidden = false;
  level.setAttribute("aria-label", computer ? "Computer audio level" : "Microphone level");
  feedback.textContent = video ? "Opening webcam…" : computer ? "Opening computer audio…" : "Opening microphone…";
  placeToolbar();
  let signal = false;
  const frames = new Channel();
  frames.onmessage = data => {
    if (testing !== current || current.stopped) return;
    const first = preview.hidden && level.hidden;
    if (video) {
      preview.hidden = false;
      const image = new ImageData(new Uint8ClampedArray(data), preview.width, preview.height);
      preview.getContext("2d").putImageData(image, 0, 0);
    } else {
      level.hidden = false;
      level.value = new Uint8Array(data)[0];
      signal ||= level.value > 0;
    }
    if (computer) {
      feedback.textContent = signal ? "Computer audio detected." : "Listening for 10 seconds. Play sound in your app.";
    } else if (first) {
      feedback.textContent = video ? "Live preview · 10 seconds" : "Speak into the microphone · 10 seconds";
    }
    if (first) placeToolbar();
  };
  current.done = (async () => {
    try {
      const generation = await invoke("movie_test_stop");
      if (current.stopped) return;
      await invoke("movie_test", { generation, id: select.value, camera: video, system: computer, frames });
      if (computer) {
        feedback.textContent = signal ? "Computer audio detected." : "No signal. Play sound and test another playback device or mix.";
      } else {
        feedback.textContent = video ? "Webcam test finished." : signal ? "Microphone signal detected." : "No signal detected. Check mute and input volume.";
      }
    } catch (reason) {
      feedback.textContent = String(reason);
    } finally {
      testing = null;
      hidePreview();
      testButtons();
      if (phase === "ready") placeToolbar();
    }
  })();
}
findSound.onclick = async () => {
  if (phase !== "ready" || testing) return;
  const current = { finding: true, stopped: false };
  testing = current;
  check.hidden = false;
  feedback.textContent = "Checking playback devices… Keep your video playing.";
  testButtons();
  placeToolbar();
  let found = false;
  current.done = (async () => {
    try {
      const generation = await invoke("movie_test_stop");
      if (current.stopped) return;
      const ids = await invoke("find_playback", { generation });
      if (current.stopped) return;
      const matches = ids.map(id => Array.from(system.options).find(o => o.value === id)).filter(Boolean);
      if (!matches.length) {
        feedback.textContent = "No playback detected. Play a video and try again, or choose a mixer input and click Test.";
        return;
      }
      system.value = matches[0].value;
      system.title = matches[0].text;
      soundHint.textContent = matches.length > 1
        ? `Several outputs playing. Selected ${system.title}. Check the meter before recording.`
        : `Sound found on ${system.title}.`;
      found = true;
    } catch (reason) {
      feedback.textContent = String(reason);
    } finally {
      testing = null;
      testButtons();
      if (phase === "ready") placeToolbar();
    }
  })();
  await current.done;
  if (found && !current.stopped) testInput(system);
};
testAudio.onclick = () => testing ? stopTest() : testInput(audio);
testSystem.onclick = () => testing ? stopTest() : testInput(system);
testCamera.onclick = () => testing ? stopTest() : testInput(camera);
audio.onchange = camera.onchange = system.onchange = async () => {
  if (!system.disabled) {
    const name = system.selectedOptions[0]?.text || "";
    system.title = name;
    soundHint.textContent = !system.value ? soundPrompt : system.value.startsWith("input:")
      ? `Input · ${name}. If this mix includes your voice, leave Microphone off to avoid echo.`
      : `All apps playing through ${name}. Play sound and click Test to check the level.`;
  }
  await stopTest();
  testButtons();
  if (phase === "ready") placeToolbar();
};

async function loadInputs() {
  const run = ++generation;
  if (testing || !check.hidden) {
    loadingInputs = record.disabled = true;
    await stopTest();
    if (run !== generation || phase !== "ready") return;
  }
  inputs.hidden = format.value !== "project";
  clearFrame();
  storage.classList.remove("problem");
  pointerButton.hidden = false;
  box.hidden = false;
  size.textContent = `${chosen.width} × ${chosen.height}`;
  loadingInputs = record.disabled = !inputs.hidden;
  placeToolbar();
  if (inputs.hidden) return;
  storage.textContent = "Looking for devices…";
  source.replaceChildren(new Option("Full screen", ""));
  if (chosen.width !== image.naturalWidth || chosen.height !== image.naturalHeight) {
    source.add(new Option("Selected region", "region", true, true));
  }
  system.replaceChildren(new Option("Off", ""));
  soundHint.parentElement.hidden = true;
  audio.replaceChildren(new Option("Off", ""));
  camera.replaceChildren(new Option("Off", ""));
  testButtons();
  try {
    const devices = await invoke("movie_inputs");
    if (run !== generation) return;
    soundDevices(devices.system, devices.system_error);
    for (const [select, list] of [[source, devices.windows], [camera, devices.camera], [audio, devices.audio]]) {
      for (const [id, name] of list) select.add(new Option(name, String(id)));
      if (!list.length && select !== source) select.options[0].text = "Off · No device found";
    }
    storage.textContent = guidance;
    loadingInputs = record.disabled = false;
  } catch (reason) {
    if (run === generation) {
      storage.classList.add("problem");
      storage.textContent = String(reason);
    }
  }
  if (phase === "ready") placeToolbar();
}
document.querySelector("#full").onclick = fullScreen;
document.querySelector("#movie").onclick = videoProject;
format.onchange = loadInputs;
source.onchange = updateSource;

async function startRecording() {
  if (phase !== "ready" || !chosen || loadingInputs || testing?.finding) return;
  phase = "finishing";
  try {
    await stopTest();
    const movie = inputs.hidden ? null : {
      window: source.value && source.value !== "region" ? Number(source.value) : null,
      system: system.value || null,
      fps: Number(document.querySelector("#fps").value),
      audio: audio.value || null,
      camera: camera.value || null,
      tracking: document.querySelector("#track-cursor").checked,
      monitor: !!camera.value && monitorCamera.checked
    };
    const shade = !guide.parentElement.hidden && guide.checked;
    if (shade) {
      document.body.classList.add("guiding");
      Object.assign(box.style, {
        left: `${100 * chosen.x / image.naturalWidth}%`, top: `${100 * chosen.y / image.naturalHeight}%`,
        width: `${100 * chosen.width / image.naturalWidth}%`, height: `${100 * chosen.height / image.naturalHeight}%`
      });
    }
    await invoke("recording_start", { region: chosen, pointer: pointerShown(), movie, shade });
  } catch (reason) {
    document.body.classList.remove("guiding");
    await invoke("report_capture", { message: String(reason) });
  } finally {
    clear();
  }
}

document.addEventListener("pointerdown", event => {
  if ((phase !== "selecting" && phase !== "ready") || event.button !== 0 || toolbar.contains(event.target) || hint.contains(event.target)) return;
  event.preventDefault();
  if (framing.value) {
    const corner = event.target.dataset.corner;
    const move = !corner && box.contains(event.target);
    const start = corner ? {
      x:chosen.x + (corner.includes("w") ? chosen.width : 0),
      y:chosen.y + (corner.includes("n") ? chosen.height : 0)
    } : pixelPoint(event);
    frameDrag = { start, original:chosen, origin:pixelPoint(event), size:frameSizeSelect.value, corner, move, pointer:event.pointerId };
    phase = "framing";
    toolbar.hidden = true;
    document.body.setPointerCapture(event.pointerId);
    return;
  }
  // Dragging again chooses another area.
  if (testing || !check.hidden) stopTest();
  phase = "selecting";
  chosen = undefined;
  hint.hidden = true;
  toolbar.hidden = true;
  anchor = point(event);
  document.body.setPointerCapture(event.pointerId);
});
document.addEventListener("pointermove", event => {
  if (frameDrag?.pointer === event.pointerId) return dragFrame(event);
  if (!anchor || phase !== "selecting") return;
  const end = point(event);
  box.hidden = false;
  Object.assign(box.style, {
    left: Math.min(anchor.x, end.x) + "px",
    top: Math.min(anchor.y, end.y) + "px",
    width: Math.abs(end.x - anchor.x) + "px",
    height: Math.abs(end.y - anchor.y) + "px"
  });
});
document.addEventListener("pointerup", event => {
  if (frameDrag?.pointer === event.pointerId) {
    dragFrame(event);
    frameDrag = null;
    phase = "ready";
    placeToolbar();
    return;
  }
  if (!anchor || phase !== "selecting") return;
  const end = point(event);
  const px = x => Math.round(x * image.naturalWidth / innerWidth);
  const py = y => Math.round(y * image.naturalHeight / innerHeight);
  const width = Math.abs(px(anchor.x) - px(end.x));
  const height = Math.abs(py(anchor.y) - py(end.y));
  const region = width && height ? {
    x: px(Math.min(anchor.x, end.x)), y: py(Math.min(anchor.y, end.y)), width, height
  } : null;
  anchor = undefined;
  if (mode === "screenshot") {
    finish(region);
  } else if (region) {
    chosen = region;
    phase = "ready";
    if (!inputs.hidden) useRegion();
    size.textContent = `${width} × ${height}`;
    placeToolbar();
    record.focus();
  } else {
    if (!inputs.hidden) {
      source.value = "";
      updateSource();
    } else {
      box.hidden = true;
      showHint();
    }
  }
});
document.addEventListener("lostpointercapture", event => {
  if (frameDrag?.pointer !== event.pointerId) return;
  showFrame(frameDrag.original);
  frameSizeSelect.value = frameDrag.size;
  frameDrag = null;
  phase = "ready";
  placeToolbar();
});
document.addEventListener("pointercancel", () => {
  if (phase === "selecting") finish();
});
document.addEventListener("keydown", event => {
  if (event.key === "Escape" && frameDrag) {
    document.body.releasePointerCapture(frameDrag.pointer);
  } else if (event.key === "Escape") finish();
  else if (event.target.closest("select") || (event.key === "Enter" && event.target.closest("button"))) return;
  else if (event.key === "Enter" && phase === "ready") {
    event.preventDefault();
    startRecording();
  } else if (event.key.toLowerCase() === "p" && phase === "ready" && !event.ctrlKey && !event.metaKey && !event.altKey) {
    showPointer(!pointerShown());
  }
});
document.addEventListener("contextmenu", event => event.preventDefault());
pointerButton.onclick = () => showPointer(!pointerShown());
document.querySelector("#cancel-recording").onclick = () => finish();
record.onclick = startRecording;
