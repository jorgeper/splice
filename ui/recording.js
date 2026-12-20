const { invoke } = window.__TAURI__.core;
const controls = document.querySelector("#controls");
const review = document.querySelector("#review");
const problem = document.querySelector("#problem");
const stop = document.querySelector("#stop");
const save = document.querySelector("#save");
let loading = false;
let previewReady = false;
let previewUrl;
let polling;

function showError(reason) {
  problem.textContent = String(reason);
  problem.hidden = false;
}
function time(ms) {
  const seconds = Math.floor(ms / 1000);
  return `${String(Math.floor(seconds / 60)).padStart(2, "0")}:${String(seconds % 60).padStart(2, "0")}`;
}
async function update() {
  if (loading) return;
  loading = true;
  try {
    const status = await invoke("recording_status");
    document.querySelector("#timer").textContent = time(status.elapsedMs);
    document.querySelector("#phase").textContent = status.phase === "recording" ? "Recording" : status.phase === "finishing" ? "Finishing your clip..." : "Starting recording...";
    stop.disabled = status.phase !== "recording";
    if (status.phase === "failed") {
      controls.hidden = true;
      document.querySelector("#dismiss").hidden = false;
      showError(status.problem);
      clearInterval(polling);
    } else if (status.phase === "ready") {
      clearInterval(polling);
      controls.hidden = true;
      review.hidden = false;
      document.querySelector("#details").textContent = `${time(status.elapsedMs)} / ${status.width} x ${status.height} / GIF / No audio`;
      if (!previewReady) {
        const bytes = await invoke("recording_image");
        previewUrl = URL.createObjectURL(new Blob([bytes], { type: "image/gif" }));
        const image = document.querySelector("#clip");
        image.src = previewUrl;
        await image.decode();
        previewReady = true;
      }
    }
  } catch (reason) {
    showError(reason);
  } finally {
    loading = false;
  }
}
stop.onclick = async () => {
  stop.disabled = true;
  problem.hidden = true;
  try {
    await invoke("recording_stop");
  } catch (reason) {
    showError(reason);
  }
  await update();
};
save.onclick = async () => {
  save.disabled = true;
  problem.hidden = true;
  try {
    const name = await invoke("recording_save");
    if (name) {
      const saved = document.querySelector("#saved");
      saved.textContent = `Saved ${name}`;
      saved.hidden = false;
      document.querySelector("#discard").textContent = "Close";
    }
  } catch (reason) {
    showError(reason);
  } finally {
    save.disabled = false;
  }
};
async function discard() {
  try {
    await invoke("recording_discard");
  } catch (reason) {
    showError(reason);
  }
}
document.querySelector("#discard").onclick = discard;
document.querySelector("#dismiss").onclick = discard;
window.addEventListener("unload", () => {
  clearInterval(polling);
  if (previewUrl) URL.revokeObjectURL(previewUrl);
});
polling = setInterval(update, 250);
update();
