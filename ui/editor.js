const { invoke } = window.__TAURI__.core;
const $ = selector => document.querySelector(selector);
const canvas = $("canvas");
const ctx = canvas.getContext("2d");
const base = new Image();
const history = [];
const future = [];
const instructions = {
  arrow: "Drag from the tail to the tip.", box: "Drag to outline a rectangle.",
  pen: "Drag to draw.", highlight: "Drag over the area to highlight.",
  text: "Click where the text should start.", step: "Click to place the next number.",
  redact: "Drag to cover pixels with solid black.", crop: "Drag to keep part of the image."
};
let tool = "arrow";
let viewport;
let draft;
let pointer;
let textPoint;
let busy = false;
let queued = false;

function bounds(a, b) {
  return { x: Math.min(a.x,b.x), y: Math.min(a.y,b.y), w: Math.abs(a.x-b.x), h: Math.abs(a.y-b.y) };
}

function draw(mark) {
  const { a, b, color, size } = mark;
  const r = bounds(a,b);
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.lineWidth = size;
  ctx.strokeStyle = ctx.fillStyle = color;
  switch (mark.type) {
    case "arrow": {
      const angle = Math.atan2(b.y-a.y,b.x-a.x);
      const head = Math.min(size*5, Math.hypot(b.x-a.x,b.y-a.y)*.65);
      ctx.beginPath();
      ctx.moveTo(a.x,a.y); ctx.lineTo(b.x,b.y);
      for (const offset of [-.52,.52]) {
        ctx.moveTo(b.x,b.y);
        ctx.lineTo(b.x-head*Math.cos(angle+offset),b.y-head*Math.sin(angle+offset));
      }
      ctx.stroke(); break;
    }
    case "box": ctx.strokeRect(r.x,r.y,r.w,r.h); break;
    case "redact":
      ctx.fillStyle = "#000";
      ctx.fillRect(r.x,r.y,r.w,r.h); break;
    case "highlight":
      ctx.globalAlpha = .35;
      ctx.fillRect(r.x,r.y,r.w,r.h); break;
    case "pen":
      ctx.beginPath(); ctx.moveTo(a.x,a.y);
      for (const p of mark.points) ctx.lineTo(p.x,p.y);
      ctx.stroke();
      if (!mark.points.length) {
        ctx.beginPath(); ctx.arc(a.x,a.y,size/2,0,2*Math.PI); ctx.fill();
      }
      break;
    case "text": {
      const height = size*5;
      ctx.font = '600 '+height+'px system-ui';
      ctx.textBaseline = "top";
      mark.value.split("\n").forEach((line,i) => ctx.fillText(line,a.x,a.y+i*height*1.2));
      break;
    }
    case "step": {
      const radius = size*3.5;
      ctx.beginPath(); ctx.arc(a.x,a.y,radius,0,2*Math.PI); ctx.fill();
      ctx.fillStyle = "#fff"; ctx.textAlign = "center"; ctx.textBaseline = "middle";
      ctx.font = 'bold '+(radius*1.25)+'px system-ui';
      ctx.fillText(String(mark.number),a.x,a.y,radius*1.7); break;
    }
    case "crop":
      ctx.strokeStyle = "#fff"; ctx.lineWidth = 1; ctx.setLineDash([5,4]);
      ctx.strokeRect(r.x,r.y,r.w,r.h); break;
  }
  ctx.restore();
}

function render() {
  if (!base.naturalWidth) return;
  const crop = history.findLast(mark => mark.type === "crop");
  viewport = crop ? bounds(crop.a,crop.b) : {x:0,y:0,w:base.naturalWidth,h:base.naturalHeight};
  if (canvas.width !== viewport.w) canvas.width = viewport.w;
  if (canvas.height !== viewport.h) canvas.height = viewport.h;
  ctx.clearRect(0,0,canvas.width,canvas.height);
  ctx.save(); ctx.translate(-viewport.x,-viewport.y);
  ctx.drawImage(base,0,0);
  for (const mark of history) if (mark.type !== "crop") draw(mark);
  if (draft) draw(draft);
  ctx.restore();
  $("#dimensions").textContent = viewport.w+" × "+viewport.h+" px";
  $("#undo").disabled = busy || !history.length;
  $("#redo").disabled = busy || !future.length;
}

function scheduleRender() {
  if (queued) return;
  queued = true;
  requestAnimationFrame(() => { queued = false; render(); });
}

function add(mark) {
  history.push(mark); future.length = 0;
  render();
}
function changeHistory(redo) {
  if (busy || draft) return;
  const from = redo ? future : history;
  if (from.length) (redo ? history : future).push(from.pop());
  render();
}

function position(event) {
  const rect = canvas.getBoundingClientRect();
  const pixel = (offset, displayed, original) => Math.round(Math.min(1,Math.max(0,offset/displayed))*original);
  return { x:viewport.x+pixel(event.clientX-rect.left,rect.width,viewport.w),
    y:viewport.y+pixel(event.clientY-rect.top,rect.height,viewport.h) };
}
function markAt(point) {
  // Keep marks legible at fit-to-window zoom, while storing source-pixel coordinates.
  const scale = canvas.width / canvas.getBoundingClientRect().width;
  return {type:tool,a:point,b:point,color:$("#color").value,size:Number($("#size").value)*scale};
}
for (const button of document.querySelectorAll("[data-tool]")) {
  button.onclick = () => {
    if (draft || busy) return;
    tool = button.dataset.tool;
    for (const item of document.querySelectorAll("[data-tool]")) item.setAttribute("aria-pressed",String(item===button));
    $("#status").textContent = instructions[tool];
  };
}
canvas.onpointerdown = event => {
  if (busy || !viewport || draft || event.button !== 0) return;
  event.preventDefault();
  const mark = markAt(position(event));
  if (tool === "step") {
    mark.number = 1+history.filter(item => item.type === "step").length;
    add(mark); return;
  }
  if (tool === "text") {
    textPoint = mark; $("#caption").value = ""; $("#entry").returnValue = "";
    $("#entry").showModal(); $("#caption").focus(); return;
  }
  draft = mark;
  if (tool === "pen") draft.points = [];
  pointer = event.pointerId;
  canvas.setPointerCapture(pointer);
};
function extend(event) {
  draft.b = position(event);
  if (draft.type === "pen") draft.points.push(draft.b);
}
canvas.onpointermove = event => {
  if (!draft || event.pointerId !== pointer) return;
  extend(event); scheduleRender();
};
canvas.onpointerup = event => {
  if (!draft || event.pointerId !== pointer) return;
  if (event.clientX !== undefined) {
    const end = position(event);
    if (end.x !== draft.b.x || end.y !== draft.b.y) extend(event);
  }
  const mark = draft;
  draft = null;
  const r = bounds(mark.a,mark.b);
  if (mark.type === "pen" || (mark.type === "arrow" ? r.w || r.h : r.w && r.h)) add(mark);
  else render();
};
canvas.onpointercancel = () => { draft = null; render(); };
$("#entry").onclose = () => {
  const value = $("#caption").value.trim();
  if ($("#entry").returnValue === "add" && value) add({...textPoint,value});
  textPoint = null;
};
$("#cancelText").onclick = () => $("#entry").close();
$("#undo").onclick = () => changeHistory(false);
$("#redo").onclick = () => changeHistory(true);

async function exportImage(action) {
  if (busy || draft || !viewport) return;
  busy = true;
  $("#copy").disabled = $("#save").disabled = true;
  try {
    render();
    const blob = await new Promise((resolve,reject) => canvas.toBlob(value => value ? resolve(value) : reject(Error("Could not encode PNG.")),"image/png"));
    const result = await invoke("export_image",await blob.arrayBuffer(),{headers:{"x-splice-action":action}});
    $("#status").textContent = result || instructions[tool];
  } catch (err) {
    $("#status").textContent = String(err);
  } finally {
    busy = false;
    $("#copy").disabled = $("#save").disabled = false;
    render();
  }
}
$("#copy").onclick = () => exportImage("copy");
$("#save").onclick = () => exportImage("save");
document.addEventListener("keydown",event => {
  if ($("#entry").open || !(event.metaKey || event.ctrlKey)) return;
  switch (event.key.toLowerCase()) {
    case "z": event.preventDefault(); changeHistory(event.shiftKey); break;
    case "y": event.preventDefault(); changeHistory(true); break;
    case "c": event.preventDefault(); exportImage("copy"); break;
    case "s": event.preventDefault(); exportImage("save"); break;
  }
});

(async () => {
  let url;
  try {
    const bytes = await invoke("editor_image");
    url = URL.createObjectURL(new Blob([bytes],{type:"image/png"}));
    base.src = url; await base.decode();
    render(); canvas.hidden = false;
    $("#copy").disabled = $("#save").disabled = false;
    $("#status").textContent = instructions[tool];
  } catch (error) {
    $("#status").textContent = String(error);
  } finally {
    if (url) URL.revokeObjectURL(url);
  }
})();

const appearance = $(".appearance");
document.addEventListener("pointerdown", event => {
  if (appearance.open && !appearance.contains(event.target)) appearance.open = false;
});
document.addEventListener("keydown", event => {
  if (event.key === "Escape" && appearance.open) {
    appearance.open = false;
    appearance.querySelector("summary").focus();
  }
});
