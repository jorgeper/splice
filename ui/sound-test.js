import { playbackOptions } from "./playback.js";

const { invoke, Channel } = window.__TAURI__.core;
const { selected, devices } = window.soundSetup;
const system = document.querySelector("#system");
const find = document.querySelector("#find");
const done = document.querySelector("#done");
const level = document.querySelector("#level");
const feedback = document.querySelector("#feedback");

playbackOptions(system, devices);
system.value = selected;
find.hidden = !devices.some(([id]) => id.startsWith("output:"));
document.querySelector("#grip").onmousedown = event => {
  if (event.button === 0) invoke("move_recorder");
};

let revision = 0;
let pending;
let closing = false;

function status(message) {
  feedback.textContent = feedback.title = message;
}

// Release the previous device before opening another stream or searching.
// A newer selection or Done invalidates all pending callbacks.
async function listen(search = false) {
  const current = ++revision;
  level.value = 0;
  find.disabled = search;
  system.disabled = search;
  try {
    const generation = await invoke("movie_test_stop");
    await pending?.catch(() => {});
    if (revision !== current) return;
    if (search) {
      status("Checking playback devices… Keep the video playing.");
      pending = invoke("find_playback", { generation });
      const ids = await pending;
      if (revision !== current) return;
      const match = ids.find(id => Array.from(system.options).some(o => o.value === id));
      if (!match && !system.value) {
        status("No sound found. Play a video and retry, or pick a device.");
        return;
      }
      if (match) system.value = match;
      system.disabled = find.disabled = false;
    }
    system.title = system.selectedOptions[0]?.text || "";
    if (!system.value) {
      status(find.hidden ? "Choose an audio input or mix." : "Start a video in your browser, then click Find sound.");
      return;
    }
    status("Opening audio device…");
    const frames = new Channel();
    let lastSignal = -Infinity;
    frames.onmessage = data => {
      if (revision !== current) return;
      level.value = new Uint8Array(data)[0];
      const now = performance.now();
      if (level.value) lastSignal = now;
      const message = now - lastSignal < 1000
        ? "Sound detected. Click Done to keep this device."
        : "Listening… Play a video or try another device.";
      if (feedback.textContent !== message) status(message);
    };
    pending = invoke("movie_test", { generation, id:system.value, camera:false, system:true, frames });
    await pending;
  } catch (error) {
    if (revision === current) status(String(error));
  } finally {
    if (revision === current) {
      pending = null;
      system.disabled = find.disabled = false;
      level.value = 0;
    }
  }
}

async function finish(save) {
  if (closing) return;
  closing = true;
  ++revision;
  done.disabled = find.disabled = system.disabled = true;
  try {
    await invoke("movie_test_stop");
    await pending?.catch(() => {});
    await invoke("arrange_action", { action:save ? { sound:system.value } : "cancel" });
  } catch (error) {
    closing = false;
    done.disabled = find.disabled = system.disabled = false;
    status(String(error));
  }
}
system.onchange = () => listen();
find.onclick = () => listen(true);
done.onclick = () => finish(true);
document.addEventListener("keydown", event => {
  if (event.key === "Escape") finish(false);
});
listen();
