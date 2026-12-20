const { invoke } = window.__TAURI__.core;
const image = document.querySelector("#frame");
const box = document.querySelector("#selection");
const toolbar = document.querySelector("#recording-toolbar");
const hint = document.querySelector("#recording-hint");
const record = document.querySelector("#start-recording");
const reselect = document.querySelector("#reselect");
let phase = "idle";
let mode = "screenshot";
let selectedRegion;
let anchor;
let frameUrl;

function point(event) {
  return {
    x: Math.min(innerWidth, Math.max(0, event.clientX)),
    y: Math.min(innerHeight, Math.max(0, event.clientY))
  };
}

function clear() {
  image.removeAttribute("src");
  if (frameUrl) URL.revokeObjectURL(frameUrl);
  frameUrl = undefined;
  anchor = undefined;
  box.hidden = true;
  toolbar.hidden = true;
  hint.hidden = true;
  selectedRegion = undefined;
  record.disabled = true;
  reselect.hidden = true;
  phase = "idle";
}

async function finish(region = null) {
  if (phase !== "selecting" && phase !== "ready") return;
  phase = "finishing";
  try {
    await invoke("finish", { region });
  } catch (reason) {
    await invoke("report", { message: String(reason) });
  } finally {
    clear();
  }
}

window.startCapture = async (captureMode = "screenshot") => {
  if (phase !== "idle") return;
  phase = "loading";
  mode = captureMode;
  let reportingCommand = "report_capture";
  try {
    const bytes = await invoke("freeze");
    reportingCommand = "report";
    frameUrl = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
    image.src = frameUrl;
    await image.decode();
    window.getSelection()?.removeAllRanges();
    await invoke("reveal");
    phase = "selecting";
    toolbar.hidden = mode !== "recording";
    hint.hidden = mode !== "recording";
    document.querySelector("#screenshot-mode").setAttribute("aria-pressed", String(mode === "screenshot"));
    document.querySelector("#recording-mode").setAttribute("aria-pressed", String(mode === "recording"));
  } catch (reason) {
    await invoke("finish", { region: null }).finally(clear);
    await invoke(reportingCommand, { message: String(reason) });
  }
};

document.addEventListener("pointerdown", event => {
  if ((phase !== "selecting" && phase !== "ready") || event.button !== 0 || event.target.closest("#recording-toolbar")) return;
  event.preventDefault();
  phase = "selecting";
  selectedRegion = undefined;
  record.disabled = true;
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
    selectedRegion = region;
    phase = "ready";
    record.disabled = false;
    reselect.hidden = false;
    hint.textContent = "Ready to record. The controls will not appear in your clip.";
  } else {
    box.hidden = true;
  }
});
document.addEventListener("pointercancel", () => finish());
document.addEventListener("keydown", event => {
  if (event.key === "Escape") finish();
});
document.addEventListener("contextmenu", event => event.preventDefault());
document.querySelector("#cancel-recording").onclick = () => finish();
reselect.onclick = () => {
  if (phase !== "ready") return;
  phase = "selecting";
  box.hidden = true;
  selectedRegion = undefined;
  record.disabled = true;
  reselect.hidden = true;
  hint.textContent = "Drag the area you want to record";
};
document.querySelector("#screenshot-mode").onclick = () => {
  if (phase !== "selecting" && phase !== "ready") return;
  mode = "screenshot";
  if (selectedRegion) finish(selectedRegion);
  else {
    toolbar.hidden = true;
    hint.hidden = true;
  }
};
record.onclick = async () => {
  if (phase !== "ready" || !selectedRegion) return;
  phase = "finishing";
  record.disabled = true;
  try {
    await invoke("recording_start", { region: selectedRegion });
  } catch (reason) {
    await invoke("report_capture", { message: String(reason) });
  } finally {
    clear();
  }
};
