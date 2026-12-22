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
const camera = document.querySelector("#camera");
const monitorCamera = document.querySelector("#monitor-camera");
const guide = document.querySelector("#guide");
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
// idle, loading, selecting, ready (an area to record is chosen), finishing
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

function showHint() {
  captureLabel.textContent = mode === "screenshot" ? "Screenshot"
    : format.value === "project" ? "Video project" : "Animated GIF";
  recordingOptions.hidden = mode !== "recording" || format.value !== "gif" || !!chosen;
  hint.hidden = false;
}

window.startCapture = async (captureMode = "screenshot") => {
  if (phase !== "idle") return;
  phase = "loading";
  document.body.classList.remove("guiding");
  box.hidden = true;
  document.querySelector("#system").checked = false;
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

// Beside the selection: centred below it, above it when there is no room, or inside its bottom edge.
function placeToolbar() {
  const region = chosen && !box.hidden && (chosen.width !== image.naturalWidth || chosen.height !== image.naturalHeight);
  guide.parentElement.hidden = !region;
  if (region) hint.hidden = true;
  else showHint();
  monitorCamera.parentElement.hidden = !camera.value;
  const area = box.getBoundingClientRect();
  toolbar.hidden = false;
  const width = toolbar.offsetWidth;
  const height = toolbar.offsetHeight;
  const gap = 12;
  const left = Math.max(gap, Math.min(area.left + (area.width - width) / 2, innerWidth - width - gap));
  const top = area.bottom + gap + height <= innerHeight - gap ? area.bottom + gap
    : area.top - gap - height >= gap ? area.top - gap - height
    : Math.max(gap, area.bottom - gap - height);
  toolbar.style.left = left + "px";
  toolbar.style.top = top + "px";
}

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

function testButtons() {
  for (const [button, select, name] of [[testAudio, audio, "microphone"], [testCamera, camera, "webcam"]]) {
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
  const current = { select, stopped: false };
  testing = current;
  testButtons();
  check.hidden = false;
  feedback.textContent = video ? "Opening webcam…" : "Opening microphone…";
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
    if (first) {
      feedback.textContent = video ? "Live preview · 10 seconds" : "Speak into the microphone · 10 seconds";
      placeToolbar();
    }
  };
  current.done = (async () => {
    try {
      const generation = await invoke("movie_test_stop");
      if (current.stopped) return;
      await invoke("movie_test", { generation, id: select.value, camera: video, frames });
      feedback.textContent = video ? "Webcam test finished." : signal ? "Microphone signal detected." : "No signal detected. Check mute and input volume.";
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
testAudio.onclick = () => testing ? stopTest() : testInput(audio);
testCamera.onclick = () => testing ? stopTest() : testInput(camera);
audio.onchange = camera.onchange = async () => {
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
  audio.replaceChildren(new Option("Off", ""));
  camera.replaceChildren(new Option("Off", ""));
  testButtons();
  try {
    const devices = await invoke("movie_inputs");
    if (run !== generation) return;
    for (const [select, list] of [[source, devices.windows], [camera, devices.camera], [audio, devices.audio]]) {
      for (const [id, name] of list) select.add(new Option(name, String(id)));
      if (!list.length && select !== source) select.options[0].text = "Off · No device found";
    }
    storage.textContent = guidance;
    loadingInputs = record.disabled = false;
  } catch (reason) {
    if (run === generation) storage.textContent = String(reason);
  }
  if (phase === "ready") placeToolbar();
}
document.querySelector("#full").onclick = fullScreen;
document.querySelector("#movie").onclick = videoProject;
format.onchange = loadInputs;
source.onchange = updateSource;

async function startRecording() {
  if (phase !== "ready" || !chosen || loadingInputs) return;
  phase = "finishing";
  try {
    await stopTest();
    const movie = inputs.hidden ? null : {
      window: source.value && source.value !== "region" ? Number(source.value) : null,
      system: document.querySelector("#system").checked,
      fps: Number(document.querySelector("#fps").value),
      audio: audio.value || null,
      camera: camera.value || null,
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
    if (!inputs.hidden) {
      if (!source.querySelector("[value=region]")) source.add(new Option("Selected region", "region"));
      source.value = "region";
      pointerButton.hidden = false;
    }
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
document.addEventListener("pointercancel", () => {
  if (phase === "selecting") finish();
});
document.addEventListener("keydown", event => {
  if (event.key === "Escape") finish();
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
