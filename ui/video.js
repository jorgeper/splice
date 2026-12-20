const { invoke } = window.__TAURI__.core;
const $ = selector => document.querySelector(selector);
const canvas = $("canvas");
const ctx = canvas.getContext("2d");
const animation = $("#animation");
const play = $("#play");
const bigPlay = $("#bigPlay");
const actions = ["#play", "#save", "#copy"].map($);
let info;
// Frame by frame where the web view can decode GIFs (WebView2); otherwise the
// <img> plays it and the canvas holds the frame it was paused on.
let decoder;
let frameCount = 0;
let index = 0;
let position = 0;
let playing = false;
// Each play starts a new run; a frame from an older one is dropped.
let run = 0;
let timer;
let startedAt = 0;
let busy = false;
let note = "";
let url;

function clock(ms) {
  const seconds = Math.floor(ms / 1000);
  return `${String(Math.floor(seconds / 60)).padStart(2, "0")}:${String(seconds % 60).padStart(2, "0")}`;
}
function render() {
  if (!info) return;
  const at = decoder || !playing ? position : (performance.now() - startedAt) % info.durationMs;
  $("#dimensions").textContent = `${clock(at)} / ${clock(info.durationMs)} · ${info.width} × ${info.height} px`;
  $("#status").textContent = note || (playing ? "Space pauses" : "Space plays");
}

async function draw(frameIndex) {
  const { image } = await decoder.decode({ frameIndex });
  ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
  const duration = Math.max(20, (image.duration ?? 100000) / 1000);
  image.close();
  return duration;
}
async function step(current) {
  const shown = index;
  const duration = await draw(shown);
  if (current !== run) return;
  timer = setTimeout(() => {
    if (current !== run) return;
    index = (shown + 1) % frameCount;
    position = index === 0 ? 0 : position + duration;
    render();
    step(current);
  }, duration);
}

function setPlaying(next) {
  if (!info || next === playing) return;
  playing = next;
  run++;
  clearTimeout(timer);
  const label = playing ? "Pause" : "Play";
  play.setAttribute("aria-label", label);
  play.title = `${label} (Space)`;
  play.querySelector("use").setAttribute("href", `tofu/icons.svg#${playing ? "pause" : "play"}`);
  bigPlay.hidden = playing;
  note = "";
  if (decoder) {
    if (playing) step(run).catch(showError);
  } else if (playing) {
    startedAt = performance.now() - position;
    animation.hidden = false;
    canvas.hidden = true;
  } else {
    position = (performance.now() - startedAt) % info.durationMs;
    ctx.drawImage(animation, 0, 0, canvas.width, canvas.height);
    canvas.hidden = false;
    animation.hidden = true;
  }
  render();
}
setInterval(() => { if (playing && !decoder) render(); }, 250);
const toggle = () => setPlaying(!playing);
play.onclick = toggle;
bigPlay.onclick = () => setPlaying(true);
canvas.onclick = toggle;
animation.onclick = toggle;

function showError(error) {
  note = String(error);
  render();
}
async function act(command, done) {
  if (busy || !info) return;
  busy = true;
  for (const button of actions) button.disabled = true;
  $("#reveal").disabled = true;
  try {
    done(await invoke(command));
  } catch (error) {
    note = String(error);
  } finally {
    busy = false;
    for (const button of actions) button.disabled = false;
    $("#reveal").disabled = !info.saved;
    render();
  }
}
const save = () => act("video_save", name => {
  if (!name) return;
  info.saved = name;
  note = `Saved ${name}`;
});
// Splice closes this window and goes back to the app you recorded from.
const copy = () => act("video_copy", result => { note = result; });
$("#save").onclick = save;
$("#copy").onclick = copy;
$("#reveal").onclick = () => act("video_reveal", () => {});

document.addEventListener("keydown", event => {
  if (event.metaKey || event.ctrlKey) {
    const key = event.key.toLowerCase();
    if (key === "s") { event.preventDefault(); save(); }
    else if (key === "c") { event.preventDefault(); copy(); }
  } else if (event.key === " " && !event.target.closest("button") && !event.altKey) {
    event.preventDefault();
    toggle();
  }
});
window.addEventListener("pagehide", () => {
  run++;
  clearTimeout(timer);
  decoder?.close();
  if (url) URL.revokeObjectURL(url);
});

(async () => {
  try {
    info = await invoke("video_info");
    const bytes = new Uint8Array(await invoke("video_bytes"));
    canvas.width = info.width;
    canvas.height = info.height;
    if ("ImageDecoder" in window && await ImageDecoder.isTypeSupported("image/gif")) {
      decoder = new ImageDecoder({ data: bytes, type: "image/gif" });
      await decoder.tracks.ready;
      await decoder.completed;
      frameCount = decoder.tracks.selectedTrack.frameCount;
      await draw(0);
    } else {
      url = URL.createObjectURL(new Blob([bytes], { type: "image/gif" }));
      animation.src = url;
      await animation.decode();
      ctx.drawImage(animation, 0, 0, canvas.width, canvas.height);
    }
    canvas.hidden = false;
    bigPlay.hidden = false;
    for (const button of actions) button.disabled = false;
    $("#reveal").disabled = !info.saved;
    if (info.saved) note = `Saved automatically as ${info.saved}`;
    render();
  } catch (error) {
    $("#status").textContent = String(error);
  }
})();
