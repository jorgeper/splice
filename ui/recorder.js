const { invoke } = window.__TAURI__.core;
const timer = document.querySelector("#timer");
const stop = document.querySelector("#stop");
const monitor = document.querySelector("#self");
timer.title = "Drag to move the recording controls";
monitor.onmousedown = timer.onmousedown = event => {
  if (event.button === 0) invoke("move_recorder").catch(error => { timer.title = String(error); });
};
const level = document.querySelector("#system-level");
const mic = document.querySelector("#mic-level");
let lastSignal = 0;
let stopping = false;

function clock(ms) {
  const seconds = Math.floor(ms / 1000);
  return `${String(Math.floor(seconds / 60)).padStart(2, "0")}:${String(seconds % 60).padStart(2, "0")}`;
}
async function update() {
  try {
    const status = await invoke("recording_status");
    if (status.phase === "recording" && !stopping) {
      timer.textContent = clock(status.elapsedMs);
      stop.disabled = false;
      if (status.micLevel != null) {
        mic.parentElement.hidden = false;
        mic.value = status.micLevel;
      }
      if (status.systemLevel != null) {
        level.parentElement.hidden = false;
        level.value = status.systemLevel;
        if (level.value) lastSignal = status.elapsedMs;
        const silent = status.elapsedMs - lastSignal >= 3000;
        level.parentElement.classList.toggle("silent", silent);
        level.parentElement.firstChild.textContent = silent ? "PC silent" : "Computer";
        level.title = silent ? "No computer audio detected in the last 3 seconds" : "Computer audio";
      }
      if (status.monitor) {
        monitor.hidden = false;
        const data = await invoke("recorder_frame");
        if (data.byteLength) {
          const image = new ImageData(new Uint8ClampedArray(data), monitor.width, monitor.height);
          monitor.getContext("2d").putImageData(image, 0, 0);
        }
      }
    } else if (status.phase === "finishing" || stopping) {
      mic.parentElement.hidden = level.parentElement.hidden = true;
      timer.textContent = "Finishing…";
      stop.disabled = true;
    }
  } catch (error) {
    timer.title = String(error);
  } finally {
    setTimeout(update, monitor.hidden ? 250 : 125);
  }
}
stop.onclick = async () => {
  stopping = true;
  stop.disabled = true;
  timer.textContent = "Finishing…";
  await invoke("recording_stop").catch(() => {});
};
update();
