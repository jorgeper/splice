import { cameraBox } from "./timeline.js";

const $ = id => document.getElementById(id);

// Compose the current frame in project coordinates. The output framing
// applies after the webcam, annotations and any saved project crop.
function preview(project, edit, preset, width, height) {
  const canvas = $("sample");
  const scale = Math.min(720 / width, 640 / height);
  canvas.width = Math.round(width * scale);
  canvas.height = Math.round(height * scale);
  const ctx = canvas.getContext("2d");
  const area = edit.frameCrop ?? { x:0, y:0, width:project.width, height:project.height };
  const factor = (preset.fill ? Math.max : Math.min)(width / area.width, height / area.height);
  const at = preset.fill ? preset.focus / 100 : 0.5;
  ctx.fillStyle = "black";
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.scale(scale, scale);
  ctx.translate((width - area.width * factor) * at, (height - area.height * factor) * at);
  ctx.scale(factor, factor);
  ctx.beginPath();
  ctx.rect(0, 0, area.width, area.height);
  ctx.clip();
  if (!$("transition").hidden) {
    ctx.drawImage($("transition"),0,0);
    return factor;
  }
  ctx.translate(-area.x, -area.y);
  if ($("screen").readyState >= 2) ctx.drawImage($("screen"), 0, 0, project.width, project.height);
  if (!$("pip").hidden && $("camera").readyState >= 2) {
    const box = cameraBox(edit, project.width, project.height);
    const c = edit.crop;
    ctx.drawImage($("camera"), c.left * 6.4, c.top * 3.6, (c.right-c.left)*6.4, (c.bottom-c.top)*3.6,
      box.x, box.y, box.width, box.height);
  }
  if (!$("ink").hidden) ctx.drawImage($("ink"), 0, 0);
  return factor;
}

export function prepare(project, edit, total, selection, publish) {
  const dialog = $("prepare");
  $("useSelection").hidden = !selection;
  $("selectionOnly").checked = !!selection;
  function refresh() {
    const short = $("aspect").value === "short";
    for (const option of $("quality").options) option.disabled = short && Number(option.value) > 1080;
    if (short && Number($("quality").value) > 1080) $("quality").value = "1080";
    const quality = Number($("quality").value);
    const fill = $("framing").value === "fill";
    const focus = Number($("focus").value);
    $("shift").hidden = !fill;
    const [start, end] = $("selectionOnly").checked && selection ? selection : [0, total];
    const preset = { short, quality, fill, focus, start, end };
    const long = quality * 16 / 9;
    const [w,h] = short ? [quality,long] : [long,quality];
    const seconds = (end - start) / project.fps;
    const factor = preview(project, edit, preset, w, h);
    $("spec").textContent = `${w} × ${h} · ${project.fps} fps · ${seconds.toFixed(2)} s`;
    const invalid = short && seconds > 180;
    $("saveYoutube").disabled = invalid;
    $("advice").textContent = invalid ? "Shorts can be up to 3 minutes. Mark a shorter range with Set start and Set end."
      : [fill ? "Check the crop for clipped text or webcam." : "Fit keeps the full picture and adds black bars if needed.",
         factor > 1.001 ? "This size upscales your recording." : ""].join(" ");
    return preset;
  }
  $("aspect").onchange = () => {
    $("framing").value = $("aspect").value === "short" ? "fill" : "fit";
    $("focus").value = 50;
    refresh();
  };
  dialog.oninput = refresh;
  $("back").onclick = () => dialog.close();
  $("saveYoutube").onclick = () => {
    const youtube = refresh();
    if ($("saveYoutube").disabled) return;
    dialog.close();
    publish({ youtube });
  };
  for (const media of [$("screen"), $("camera")]) media.addEventListener("seeked", refresh);
  dialog.onclose = () => {
    for (const media of [$("screen"), $("camera")]) media.removeEventListener("seeked", refresh);
  };
  refresh();
  dialog.showModal();
}

const { invoke } = window.__TAURI__.core;
$("chooseUpload").onclick = async () => {
  try {
    const item = await invoke("youtube_choose");
    if (item) {
      $("prepare").close();
      offerUpload(item);
    }
  } catch (error) {
    $("advice").textContent = String(error);
  }
};

export function offerUpload({file, bytes}) {
  const dialog = $("upload");
  const form = $("publishForm");
  const status = $("uploadStatus");
  const send = $("send");
  const visibility = $("privacy");
  form.reset();
  send.hidden = false;
  $("uploadFile").textContent = `${file} · ${(bytes / 1e6).toFixed(2)} MB`;
  $("videoTitle").value = file.split(/[\\/]/).pop().replace(/\.mp4$/i, "").slice(0, 100);
  status.textContent = "Your MP4 is saved locally. Check the video before sharing. Sign in to choose a channel and send this file to YouTube.";
  visibility.onchange = () => {
    send.textContent = {private:"Sign in & upload privately", unlisted:"Sign in & upload unlisted", public:"Sign in & publish publicly"}[visibility.value];
  };
  visibility.onchange();
  $("dismiss").onclick = () => dialog.close();
  dialog.oncancel = event => { if (send.disabled) event.preventDefault(); };
  form.onsubmit = async event => {
    event.preventDefault();
    if (send.disabled || send.hidden) return;
    const details = {
      title: $("videoTitle").value.trim(), description: $("description").value,
      privacy: visibility.value, kids: $("kids").value === "yes"
    };
    for (const control of form.elements) control.disabled = true;
    status.textContent = "Complete Google sign-in in your browser. Keep Splice open until the upload finishes.";
    try {
      const result = await invoke("youtube_upload", { details });
      status.textContent = `Uploaded · ${result.status.privacyStatus} · https://youtu.be/${result.id}`;
      send.hidden = true;
    } catch (error) {
      status.textContent = String(error);
    } finally {
      for (const control of form.elements) control.disabled = false;
    }
  };
  dialog.showModal();
}
