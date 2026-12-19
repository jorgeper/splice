// In-memory UI simulation only. Never calls the native capture or filesystem APIs.
const variants = {
  A: ["Capture toolbar", "One selection flow for screenshots and recordings. The controls stay close to the region."],
  B: ["Guided recorder", "A small companion window makes each step explicit. Select, record, then save."],
  C: ["Tray-first", "Start from the Splice tray menu. While recording, only a timer and Stop remain."],
};
const params = new URLSearchParams(location.search);
let variant = Object.hasOwn(variants, params.get("variant")) ? params.get("variant") : "A";
let phase = "idle";
let format = "MP4";
let region = null;
let startedAt = 0;
let elapsed = 0;
let playing = false;
let drag = null;
const app = document.querySelector("#app");
const time = () => {
  const seconds = Math.floor(elapsed / 1000);
  return `${String(Math.floor(seconds / 60)).padStart(2, "0")}:${String(seconds % 60).padStart(2, "0")}`;
};
const button = (label, action, style = "") => `<button class="btn ${style}" data-action="${action}">${label}</button>`;
const formatPicker = () => `<select class="format" aria-label="Recording format"><option ${format === "MP4" ? "selected" : ""}>MP4</option><option ${format === "GIF" ? "selected" : ""}>GIF</option></select>`;
const scene = () => `<div class="scene" aria-label="Simulated desktop">
  <div class="sample-window"><div class="window-top"><span class="dots">&#9679;&#9679;&#9679;</span>Demo project / Today</div>
  <div class="sample-content"><div class="eyebrow">A LITTLE PROGRESS</div><h2>Make room for ideas.</h2>
  <p>A sample window to demonstrate your recording area.</p>
  <div class="sample-row"><span class="sample-check"></span>Sketch the next idea</div>
  <div class="sample-row"><span class="sample-check"></span>Share a quick demo</div>
  <div class="sample-row"><span class="sample-check"></span>Keep things simple</div>
  <div class="moving-dot"></div></div></div></div>`;
function selection() {
  if (!region) return "";
  return `<div class="selection" style="left:${region.x}%;top:${region.y}%;width:${region.w}%;height:${region.h}%"><span class="region-label">Selected region${phase === "recording" ? " / Recording" : ""}</span></div>`;
}
const clock = () => `<span class="timer"><span class="red-dot"></span><span data-clock>${time()}</span></span>`;
function captureToolbar() {
  let controls;
  if (phase === "idle") {
    controls = `<div class="segmented">${button("Screenshot", "screenshot")}${button("Record", "choose", "active")}</div>${formatPicker()}${button("Select area", "choose", "primary")}`;
  } else if (phase === "selecting") {
    controls = `${button("Use demo area", "preset", "primary")}${button("Cancel", "reset", "quiet")}`;
  } else if (phase === "ready") {
    controls = `${formatPicker()}${button("Record", "start", "record")}${button("Reselect", "choose")}${button("Cancel", "reset", "quiet")}`;
  } else {
    controls = `${clock()}${button("Stop", "stop", "stop")}<span class="metadata">No audio</span>`;
  }
  return `<div class="stage ${phase === "selecting" ? "selecting" : ""} ${phase === "recording" ? "live" : ""}" id="desktop">${scene()}${selection()}
    ${phase === "selecting" ? '<div class="screen-hint">Drag an area to record</div>' : ""}
    <div class="toolbar">${controls}</div></div>
    <p class="footnote">The toolbar sits outside the selected region. In the real app, recording controls must never appear in the saved clip.</p>`;
}
function guidedRecorder() {
  const recording = phase === "recording";
  const ready = phase === "ready";
  const title = recording ? "Recording your region" : ready ? "Ready when you are" : "What do you want to record?";
  const description = recording ? "Use the other app normally. Stop here when you have enough." : ready ? "Your region is selected. Start recording when you are ready." : "Select just the part of your screen you want to share.";
  return `<div class="guided"><section class="recorder-panel"><div class="eyebrow">SPLICE / RECORD</div>
    <div class="steps"><span class="step ${!ready && !recording ? "active" : ""}">1</span><span class="step ${ready || recording ? "active" : ""}">2</span><span class="step">3</span></div>
    <h2>${title}</h2><p>${description}</p>
    ${recording ? clock() : `<label>Save as ${formatPicker()}</label><span class="metadata">Silent clip / No editing</span>`}
    <div class="panel-actions">${recording ? button("Stop recording", "stop", "stop") : ready ? button("Start recording", "start", "record") : button(phase === "selecting" ? "Use demo area" : "Select screen area", phase === "selecting" ? "preset" : "choose", "primary")}
    ${ready ? button("Choose another area", "choose", "quiet") : !recording && phase !== "idle" ? button("Cancel", "reset", "quiet") : ""}</div></section>
    <div class="stage ${phase === "selecting" ? "selecting" : ""} ${recording ? "live" : ""}" id="desktop">${scene()}${selection()}
    ${phase === "selecting" ? '<div class="screen-hint">Drag an area to record</div>' : ""}</div></div>`;
}
function trayRecorder() {
  const menu = `<span class="tray-icon">Splice &#9662;</span><div class="tray-menu"><strong>Splice</strong>${button("Capture region", "screenshot")}${button("Capture entire screen", "screenshot")}<hr>${button("Record region...", "choose")}<hr>${button("Settings...", "settings")}</div>`;
  const controls = phase === "recording"
    ? `<div class="mini-recorder">${clock()}${button("Stop", "stop", "stop")}</div>`
    : phase === "ready"
      ? `<div class="toolbar">${formatPicker()}${button("Record this area", "start", "record")}${button("Reselect", "choose")}${button("Cancel", "reset", "quiet")}</div>`
      : phase === "selecting"
        ? `<div class="screen-hint">Drag an area to record</div><div class="toolbar">${button("Use demo area", "preset", "primary")}${button("Cancel", "reset", "quiet")}</div>`
        : menu;
  return `<div class="stage ${phase === "selecting" ? "selecting" : ""} ${phase === "recording" ? "live" : ""}" id="desktop">${scene()}${selection()}${controls}</div>
    <p class="footnote">Adds one recording entry to the existing tray menu. No editor opens after recording; just a preview and Save.</p>`;
}
function review() {
  const saved = phase === "saved";
  return `<section class="review"><div class="eyebrow">SPLICE / ${saved ? "MOCK SAVE COMPLETE" : "RECORDING COMPLETE"}</div><h2>Your clip is ready</h2>
    <span class="metadata">${time()} / ${format} / Selected region / No audio</span>
    <div class="stage ${playing ? "live" : ""}">${scene()}</div>
    <div class="review-footer"><div>${button(playing ? "Pause preview" : "Play preview", "play")}<span class="metadata">Simulated preview</span></div>
    <div>${button("Discard", "reset", "quiet")}${saved ? button("Record another", "reset", "primary") : button(`Save ${format}...`, "save", "primary")}</div></div>
    ${saved ? `<div class="saved-note" role="status">Mock saved as Splice-demo.${format.toLowerCase()}. No file was written.</div>` : '<p class="footnote">Save would open the system file dialog. No timeline, trimming, or annotation tools.</p>'}
    </section>`;
}
function surfaceState() {
  document.querySelector("#state").textContent = `variant=${variant} | phase=${phase} | format=${format} | region=${region ? "selected" : "none"} | elapsed=${time()} | preview=${playing ? "playing" : "paused"}`;
}
function render() {
  const [name, description] = variants[variant];
  document.querySelector("#variant-label").textContent = `${variant} / ${name}`;
  app.innerHTML = `<div class="eyebrow">RECORDING CONCEPT ${variant}</div><h1>${name}</h1><p class="intro">${description}</p>${phase === "review" || phase === "saved" ? review() : variant === "A" ? captureToolbar() : variant === "B" ? guidedRecorder() : trayRecorder()}`;
  surfaceState();
}
function reset() {
  phase = "idle";
  region = null;
  elapsed = 0;
  playing = false;
  drag = null;
}
function cycle(delta) {
  const keys = Object.keys(variants);
  variant = keys[(keys.indexOf(variant) + delta + keys.length) % keys.length];
  reset();
  const url = new URL(location.href);
  url.searchParams.set("variant", variant);
  history.replaceState(null, "", url);
  render();
}
document.querySelector("#previous").onclick = () => cycle(-1);
document.querySelector("#next").onclick = () => cycle(1);
document.querySelector("#reset").onclick = () => { reset(); render(); };
document.addEventListener("keydown", event => {
  if (event.target.closest("input, textarea, select, [contenteditable]")) return;
  if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
    event.preventDefault();
    cycle(event.key === "ArrowLeft" ? -1 : 1);
  } else if (event.key === "Escape" && phase !== "recording") {
    reset();
    render();
  }
});
app.addEventListener("change", event => {
  if (event.target.matches(".format")) { format = event.target.value; surfaceState(); }
});
app.addEventListener("click", event => {
  const action = event.target.closest("[data-action]")?.dataset.action;
  if (!action) return;
  if (action === "choose") { region = null; phase = "selecting"; }
  if (action === "preset") { region = { x: 18, y: 18, w: 64, h: 62 }; phase = "ready"; }
  if (action === "start" && phase === "ready") { startedAt = Date.now(); elapsed = 0; phase = "recording"; }
  if (action === "stop" && phase === "recording") { elapsed = Date.now() - startedAt; phase = "review"; }
  if (action === "play") playing = !playing;
  if (action === "save" && phase === "review") { phase = "saved"; playing = false; }
  if (action === "reset") reset();
  if (action === "screenshot" || action === "settings") {
    document.querySelector("#state").textContent = `${action === "screenshot" ? "Existing screenshot flow" : "Existing settings"} unchanged. This mock only demonstrates recording.`;
    return;
  }
  render();
});
function point(event, desktop) {
  const bounds = desktop.getBoundingClientRect();
  return {
    x: Math.max(0, Math.min(100, (event.clientX - bounds.left) / bounds.width * 100)),
    y: Math.max(0, Math.min(100, (event.clientY - bounds.top) / bounds.height * 100)),
  };
}
app.addEventListener("pointerdown", event => {
  const desktop = event.target.closest("#desktop");
  if (!desktop || phase !== "selecting" || event.target.closest("button, select") || event.button !== 0) return;
  drag = { start: point(event, desktop), desktop, pointerId: event.pointerId };
  desktop.setPointerCapture(event.pointerId);
});
app.addEventListener("pointermove", event => {
  if (!drag || drag.pointerId !== event.pointerId) return;
  const end = point(event, drag.desktop);
  region = { x: Math.min(end.x, drag.start.x), y: Math.min(end.y, drag.start.y), w: Math.abs(end.x - drag.start.x), h: Math.abs(end.y - drag.start.y) };
  drag.desktop.querySelector(".selection")?.remove();
  drag.desktop.insertAdjacentHTML("beforeend", selection());
});
app.addEventListener("pointerup", event => {
  if (!drag || drag.pointerId !== event.pointerId) return;
  const end = point(event, drag.desktop);
  region = { x: Math.min(end.x, drag.start.x), y: Math.min(end.y, drag.start.y), w: Math.abs(end.x - drag.start.x), h: Math.abs(end.y - drag.start.y) };
  drag = null;
  if (region.w > 2 && region.h > 2) phase = "ready";
  else region = null;
  render();
});
app.addEventListener("pointercancel", () => {
  if (!drag) return;
  drag = null;
  region = null;
  render();
});
setInterval(() => {
  if (phase !== "recording") return;
  elapsed = Date.now() - startedAt;
  document.querySelectorAll("[data-clock]").forEach(node => { node.textContent = time(); });
  surfaceState();
}, 200);
render();
