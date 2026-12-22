const strips = new Map();
const loading = new Map();

export async function loadStrip(track, frames) {
  const request = {};
  loading.set(track,request);
  strips.delete(track);
  const bytes = await window.__TAURI__.core.invoke("project_overview", { track });
  const url = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
  const image = new Image();
  try {
    image.src = url;
    await image.decode();
    if (loading.get(track)===request) strips.set(track, { image, frames, stride: Math.ceil(frames / 96) });
  } finally {
    URL.revokeObjectURL(url);
  }
}

export function paintStrips(clips) {
  for (const lane of document.querySelectorAll("#lanes .lane")) {
    const strip = strips.get(lane.dataset.track);
    if (!strip) continue;
    const { image, frames, stride } = strip;
    lane.querySelectorAll("canvas").forEach((canvas, i) => {
      const { start, end } = clips[i];
      const w = canvas.width = Math.max(1, Math.min(8192, Math.round(canvas.clientWidth * devicePixelRatio)));
      const h = canvas.height = Math.max(1, Math.round(canvas.clientHeight * devicePixelRatio));
      const ctx = canvas.getContext("2d");
      if (lane.dataset.track === "audio" || lane.dataset.track === "system") {
        const scale = image.width / frames;
        ctx.drawImage(image, start * scale, 0, (end - start) * scale, image.height, 0, 0, w, h);
      } else {
        const step = Math.round(h * 16 / 9);
        for (let x = 0; x < w; x += step) {
          const tile = Math.floor((start + (end - start) * x / w) / stride);
          ctx.drawImage(image, (tile % 12) * 96, Math.floor(tile / 12) * 54, 96, 54, x, 0, step, h);
        }
      }
    });
  }
}

export function clipMenu(event, actions) {
  event.preventDefault();
  const menu = document.getElementById("clipMenu");
  menu.replaceChildren();
  for (const [label, action, disabled] of actions) {
    const button = document.createElement("button");
    button.className = "t-btn quiet small";
    button.textContent = label;
    button.disabled = !!disabled;
    button.onclick = () => { menu.hidePopover(); action(); };
    menu.append(button);
  }
  menu.showPopover();
  menu.style.left = `${Math.min(event.clientX, innerWidth - menu.offsetWidth - 6)}px`;
  menu.style.top = `${Math.min(event.clientY, innerHeight - menu.offsetHeight - 6)}px`;
  menu.querySelector("button:enabled")?.focus();
}
