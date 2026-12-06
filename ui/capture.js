const { invoke } = window.__TAURI__.core;
const image = document.querySelector("#frame");
const box = document.querySelector("#selection");
let phase = "idle";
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
  phase = "idle";
}

async function finish(region = null) {
  if (phase !== "selecting") return;
  phase = "finishing";
  try {
    await invoke("finish", { region });
  } catch (reason) {
    await invoke("report", { message: String(reason) });
  } finally {
    clear();
  }
}

window.startCapture = async () => {
  if (phase !== "idle") return;
  phase = "loading";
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
  } catch (reason) {
    await invoke("finish", { region: null }).finally(clear);
    await invoke(reportingCommand, { message: String(reason) });
  }
};

document.addEventListener("pointerdown", event => {
  if (phase !== "selecting" || event.button !== 0) return;
  event.preventDefault();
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
  finish(width && height ? {
    x: px(Math.min(anchor.x, end.x)), y: py(Math.min(anchor.y, end.y)), width, height
  } : null);
});
document.addEventListener("pointercancel", () => finish());
document.addEventListener("keydown", event => {
  if (event.key === "Escape") finish();
});
document.addEventListener("contextmenu", event => event.preventDefault());
