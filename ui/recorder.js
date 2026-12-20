const { invoke } = window.__TAURI__.core;
const timer = document.querySelector("#timer");
const stop = document.querySelector("#stop");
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
    } else if (status.phase === "finishing" || stopping) {
      timer.textContent = "Finishing…";
      stop.disabled = true;
    }
  } catch {
    // Splice closes this window when the recording ends.
  }
}
stop.onclick = async () => {
  stopping = true;
  stop.disabled = true;
  timer.textContent = "Finishing…";
  await invoke("recording_stop").catch(() => {});
};
setInterval(update, 250);
update();
