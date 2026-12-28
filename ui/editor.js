import { connectAgent } from "./agent.js";
import { pose } from "./motion.js";
const { invoke } = window.__TAURI__.core;
const $ = selector => document.querySelector(selector);
// Whether keys pressed on this element are text for it. A slider, a checkbox,
// a colour and a button are not: they only keep the focus after a click.
const typing = target => target.matches('textarea, input[type=text], input[type=number], input:not([type])');
const canvas = $("canvas");
const ctx = canvas.getContext("2d");
const isVideo = canvas.id === "ink";
let video, frame = 0;
const base = new Image();
const options = $("#options");
let layers = [];
let revision = 0, exportStatus = "idle";
const past = [];
let selectedId = null;
let nextId = 1;
let dragEdit;
let widthPreview;
const defaults = { color: "#ed483d", weight: 4, brush: "ink", smooth: true, style: "solid", ends: "tip", shape: "tapered" };
// Each field has its own key so simultaneous editors can change different
// properties without overwriting one another's settings.
const preferencePrefix = "splice.tool.v1.";
// Shapes keep their geometric look until a brush is chosen for them.
// A pen stroke is a plain line until an arrowhead is chosen for it.
const typeDefaults = { box: { brush: "fineliner" }, arrow: { brush: "fineliner" }, pen: { ends: "none" } };
function toolSettings(type) {
  const settings = {...defaults, ...typeDefaults[type]};
  for (const key of Object.keys(defaults)) {
    try {
      const stored = localStorage.getItem(preferencePrefix + type + "." + key);
      if (stored === null) continue;
      const value = JSON.parse(stored);
      if (typeof value === typeof defaults[key]) settings[key] = value;
    } catch { /* A missing or invalid preference uses the tool default. */ }
  }
  return settings;
}
window.addEventListener("storage", event => {
  if (!draft && !dragEdit && !selectedMark() && (!event.key || event.key.startsWith(preferencePrefix + tool + "."))) syncInspector();
});
const future = [];
const instructions = {
  select: "Click a mark to edit it. Option/Alt-click cycles overlapping marks.",
  area: "Drag over the part to copy.",
  arrow: "Drag from the tail to the tip.", box: "Drag to outline a rectangle.",
  pen: "Drag to draw.", highlight: "Drag over the area to highlight.",
  text: "Click where the text should start.", step: "Click to place the next number.",
  redact: "Drag to cover pixels with solid black.", crop: "Drag to keep part of the image."
};
let tool = "arrow";
let viewport;
let draft;
// The part of the image that copying takes, or null for all of it. It is no
// mark: nothing in the image, its history or its saved file changes with it.
let area = null;
let pointer;
let textPoint;
let busy = false;
let queued = false;

function bounds(a, b) {
  return { x: Math.min(a.x,b.x), y: Math.min(a.y,b.y), w: Math.abs(a.x-b.x), h: Math.abs(a.y-b.y) };
}

// Join sample midpoints with quadratic curves. Keep a sharp turn when
// both adjacent segments are long enough to distinguish it from jitter.
function penCenterline({a,points,smooth}) {
  const path = new Path2D();
  path.moveTo(a.x,a.y);
  if (!smooth) {
    for (const point of points) path.lineTo(point.x,point.y);
    return path;
  }
  let previous = a;
  for (let i = 0; i + 1 < points.length; i++) {
    const point = points[i], next = points[i+1];
    const dx = point.x-previous.x, dy = point.y-previous.y;
    const nx = next.x-point.x, ny = next.y-point.y;
    if (dx*nx + dy*ny <= 0 && dx*dx + dy*dy >= 16 && nx*nx + ny*ny >= 16) {
      path.lineTo(point.x,point.y);
    }
    path.quadraticCurveTo(point.x,point.y,(point.x+next.x)/2,(point.y+next.y)/2);
    previous = point;
  }
  const end = points.at(-1) ?? a;
  path.lineTo(end.x,end.y);
  return path;
}

// Distance along a sampled path, for placing dashes and aiming arrowheads.
function pathLengths(points) {
  const lengths = [0];
  for (let i = 1; i < points.length; i++) {
    lengths.push(lengths[i-1] + Math.hypot(points[i].x-points[i-1].x,points[i].y-points[i-1].y));
  }
  return lengths;
}
function pointAlong(points,lengths,distance) {
  let i = 1;
  while (i < points.length-1 && lengths[i] < distance) i++;
  const p = points[i-1], q = points[i] ?? p, span = lengths[i]-lengths[i-1];
  const t = span ? Math.max(0,Math.min(1,(distance-lengths[i-1])/span)) : 0;
  return {x:p.x+(q.x-p.x)*t,y:p.y+(q.y-p.y)*t};
}
// Resample each dash evenly. A fast stroke has too few samples per dash to
// outline, and its spacing would thin the dash to a hairline.
function dashSegments(points,lengths,[on,off],headed,size) {
  const total = lengths.at(-1), segments = [];
  const spacing = Math.max(size*.2,Math.min(size*.7,total/(points.length-1)));
  const dash = (from,to) => {
    const count = Math.max(4,Math.ceil((to-from)/spacing));
    return Array.from({length:count+1},(_,i) => pointAlong(points,lengths,from+(to-from)*i/count));
  };
  let end = 0;
  for (let start = 0; start <= total; start += on+off) {
    end = Math.min(start+on,total);
    segments.push(on && end > start ? dash(start,end) : [pointAlong(points,lengths,start)]);
  }
  // Finish on ink so an arrowhead never floats past a gap.
  const last = Math.max(end+off*.4,total-on*.6);
  if (headed && on && last < total) segments.push(dash(last,total));
  return segments;
}
// Aim each head along the last stretch of the stroke. The final samples
// alone jitter too much to give the direction of travel.
function penHeads(mark,points,lengths) {
  const total = lengths.at(-1);
  if (!total || !mark.ends || mark.ends === "none") return [];
  const back = Math.min(total,mark.size*6);
  // An ink line is as thick as its samples are close. Give the head the
  // spacing of the stretch it ends, so it comes out as thick as the line there.
  const near = (from,to) => lengths.filter(length => length >= from && length <= to).length;
  const head = (tip,from,samples) => {
    const reach = Math.hypot(tip.x-from.x,tip.y-from.y);
    if (!reach) return null;
    const spacing = Math.max(mark.size*.2,Math.min(mark.size*2,back/Math.max(1,samples-1)));
    // Size the head for the whole stroke, as the straight arrow does for its shaft.
    const tail = {x:tip.x-(tip.x-from.x)*total/reach,y:tip.y-(tip.y-from.y)*total/reach};
    const [left,right] = arrowWings({a:tail,b:tip,size:mark.size});
    return {line:[left,tip,right],spacing};
  };
  const heads = [head(points.at(-1),pointAlong(points,lengths,total-back),near(total-back,total))];
  if (mark.ends === "both") heads.push(head(points[0],pointAlong(points,lengths,back),near(0,back)));
  return heads.filter(Boolean);
}

const penGeometry = new WeakMap();
function penShape(mark) {
  const cached = penGeometry.get(mark);
  if (cached) return cached;
  const filled = ["ink","calligraphy","fountain"].includes(mark.brush);
  const points = [mark.a,...mark.points], lengths = pathLengths(points);
  const tips = penHeads(mark,points,lengths);
  let path, heads = null;
  if (filled) {
    // A nib stroke is a filled outline, so each dash and each arrowhead
    // is outlined as a short stroke of its own.
    const dash = mark.style === "dashed" ? [mark.size*4,mark.size*2.2] : mark.style === "dotted" ? [0,mark.size*2.4] : null;
    if (dash) {
      path = new Path2D();
      for (const [a,...rest] of dashSegments(points,lengths,dash,tips.length > 0,mark.size)) {
        path.addPath(window.inkOutline({...mark,a,points:rest,taper:.35}));
      }
    } else path = window.inkOutline(mark);
    for (const tip of tips) {
      const [a,...rest] = traceLine(tip.line,mark.size,tip.spacing);
      path.addPath(window.inkOutline({a,points:rest,size:mark.size,brush:mark.brush,smooth:true}));
    }
  } else {
    path = penCenterline(mark);
    if (tips.length) {
      heads = new Path2D();
      for (const {line:[left,tip,right]} of tips) {
        heads.moveTo(left.x,left.y); heads.lineTo(tip.x,tip.y); heads.lineTo(right.x,right.y);
      }
    }
  }
  const shape = { filled, path, heads, tips: tips.flatMap(tip => tip.line) };
  // Only the active draft changes in place. Committed layers are immutable.
  if (mark !== draft) penGeometry.set(mark,shape);
  return shape;
}

// A box or arrow drawn with a nib brush is traced as pen strokes along its
// edges, so it gets the same outline as a freehand stroke of that brush.
function nibbed(mark) {
  return (mark.type === "box" || mark.type === "arrow") && ["ink","calligraphy","fountain"].includes(mark.brush);
}
// Space the samples wider mid-edge than at the corners. The brush reads
// spacing as speed, so edges thin slightly between corners like a drawn line.
function traceLine(line,size,spacing = size*.35) {
  const out = [line[0]];
  for (let i = 1; i < line.length; i++) {
    const p = line[i-1], q = line[i];
    const length = Math.hypot(q.x-p.x,q.y-p.y);
    if (!length) continue;
    const count = Math.max(2,Math.ceil(length/spacing));
    for (let step = 1; step <= count; step++) {
      const t = step/count, eased = t - .6*Math.sin(2*Math.PI*t)/(2*Math.PI);
      out.push({x:p.x+(q.x-p.x)*eased,y:p.y+(q.y-p.y)*eased});
    }
  }
  return out;
}
const nibGeometry = new WeakMap();
function nibPaths(mark) {
  const cached = nibGeometry.get(mark);
  if (cached) return cached;
  const lines = [];
  if (mark.type === "box") {
    const {x,y,w,h} = bounds(mark.a,mark.b);
    const loop = [{x,y},{x:x+w,y},{x:x+w,y:y+h},{x,y:y+h},{x,y}];
    // Run past the starting corner so the tapered ends overlap and close it.
    if (w) loop.push({x:x+Math.min(mark.size*2.5,w/3),y});
    lines.push(loop);
  } else {
    lines.push([mark.a,mark.b],...arrowHeads(mark));
  }
  const paths = lines.map(line => {
    const [a,...points] = traceLine(line,mark.size);
    return window.inkOutline({a,points,size:mark.size,brush:mark.brush,smooth:true});
  });
  // Drafts and drag previews change every frame. Committed layers are immutable.
  if (layers.includes(mark)) nibGeometry.set(mark,paths);
  return paths;
}

// Anchor the graphite grain to the stroke so moving or exporting it keeps
// the same texture. The tile is shared by strokes of the same color.
const graphiteTiles = new Map();
function graphite(mark) {
  let pattern = graphiteTiles.get(mark.color);
  if (!pattern) {
    const tile = document.createElement("canvas");
    tile.width = tile.height = 32;
    const grain = tile.getContext("2d");
    grain.fillStyle = mark.color;
    let seed = 73;
    for (let y=0; y<32; y++) {
      for (let x=0; x<32; x++) {
        seed = (1664525*seed + 1013904223) >>> 0;
        grain.globalAlpha = .22 + .65*seed/4294967296;
        grain.fillRect(x,y,1,1);
      }
    }
    pattern = ctx.createPattern(tile,"repeat");
    graphiteTiles.set(mark.color,pattern);
  }
  pattern.setTransform(new DOMMatrix().translate(mark.a.x,mark.a.y));
  return pattern;
}

export function draw(mark, ctx = canvas.getContext("2d")) {
  if (mark.aiOnly) {
    ctx.save();
    ctx.globalAlpha *= .75;
    draw({...mark, aiOnly:false, color:"#168aff"}, ctx);
    ctx.restore();
    return;
  }
  const { a, b, color, size } = mark;
  const r = bounds(a,b);
  ctx.save();
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.lineWidth = size;
  ctx.strokeStyle = ctx.fillStyle = color;
  if (mark.style === "dashed") ctx.setLineDash([size*3,size*2]);
  if (mark.style === "dotted") ctx.setLineDash([0,size*2.5]);
  if (mark.brush === "pencil" && hasStroke(mark.type)) {
    ctx.lineWidth = size*.8;
    ctx.strokeStyle = ctx.fillStyle = graphite(mark);
  }
  if (nibbed(mark)) {
    for (const path of nibPaths(mark)) ctx.fill(path);
    ctx.restore();
    return;
  }
  switch (mark.type) {
    case "arrow": {
      const outline = arrowOutline(mark);
      if (outline.length) {
        ctx.beginPath();
        ctx.moveTo(outline[0].x,outline[0].y);
        for (const p of outline.slice(1)) ctx.lineTo(p.x,p.y);
        ctx.closePath(); ctx.fill();
        break;
      }
      ctx.beginPath(); ctx.moveTo(a.x,a.y); ctx.lineTo(b.x,b.y); ctx.stroke();
      ctx.setLineDash([]);
      for (const [left, tip, right] of arrowHeads(mark)) {
        ctx.beginPath(); ctx.moveTo(left.x,left.y); ctx.lineTo(tip.x,tip.y); ctx.lineTo(right.x,right.y);
        ctx.stroke();
      }
      break;
    }
    case "box": ctx.strokeRect(r.x,r.y,r.w,r.h); break;
    case "redact":
      ctx.fillStyle = "#000";
      ctx.fillRect(r.x,r.y,r.w,r.h); break;
    case "highlight":
      ctx.globalAlpha *= .35;
      ctx.fillRect(r.x,r.y,r.w,r.h); break;
    case "pen":
      if (mark.points.length) {
        const {filled,path,heads} = penShape(mark);
        if (filled) ctx.fill(path);
        else {
          ctx.stroke(path);
          if (heads) { ctx.setLineDash([]); ctx.stroke(heads); }
        }
      } else {
        ctx.beginPath(); ctx.arc(a.x,a.y,ctx.lineWidth/2,0,2*Math.PI); ctx.fill();
      }
      break;
    case "text": {
      drawCaption(ctx, a, size, mark.value);
      break;
    }
    case "step": {
      const radius = size*3.5;
      ctx.beginPath(); ctx.arc(a.x,a.y,radius,0,2*Math.PI); ctx.fill();
      ctx.fillStyle = "#fff"; ctx.textAlign = "center"; ctx.textBaseline = "middle";
      ctx.font = 'bold '+(radius*1.25)+'px system-ui';
      ctx.fillText(String(mark.number),a.x,a.y,radius*1.7); break;
    }
    case "area":
    case "crop": {
      // Sized in screen pixels, and dark under white: a white line one image
      // pixel wide is lost on a light capture, and thinner than a screen
      // pixel on a capture scaled down to fit the window.
      const px = pixelScale();
      ctx.lineWidth = 1.5*px;
      ctx.strokeStyle = "#000"; ctx.strokeRect(r.x,r.y,r.w,r.h);
      ctx.strokeStyle = "#fff"; ctx.setLineDash([5*px,4*px]);
      ctx.strokeRect(r.x,r.y,r.w,r.h); break;
    }
  }
  ctx.restore();
}

function visible(mark) {
  return !isVideo || (mark.start <= frame && frame < mark.end);
}

// Video supplies the backdrop, clock and undo stack. Both editors use the
// same tools, hit tests, selection handles and canvas drawing paths.
export function attachVideo(callbacks) {
  video = callbacks;
  let restoreOptions = false;
  return {
    setEditing(enabled) {
      canvas.classList.toggle("drawing",enabled);
      if (!enabled) {
        restoreOptions = !options.hidden;
        showOptions(false);
      }
      syncInspector();
      if (enabled && restoreOptions) showOptions(true);
      render();
    },
    setLayers(next) {
      layers = next;
      for (const m of next) nextId = Math.max(nextId, m.id + 1);
      if (!selectedMark()) selectedId = null;
      viewport = { x: 0, y: 0, w: canvas.width, h: canvas.height };
      syncInspector();
    },
    paint(at) {
      const changed = frame !== at;
      frame = at;
      if (changed && selectedId !== null && canvas.classList.contains("drawing")) syncInspector();
      render();
    },
    select(id = null) {
      selectedId = id;
      activateTool(id === null ? "arrow" : "select");
      syncInspector();
      showOptions(id !== null);
      render();
    },
    get selected() { return canvas.classList.contains("drawing") ? selectedMark() : null; },
    get drawing() { return !!(draft || dragEdit || widthPreview); },
    nextId:()=>nextId,
    replace
  };
}

function render() {
  if (isVideo) {
    if (canvas.hidden || !viewport) return;
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    const selected = canvas.classList.contains("drawing") ? selectedMark() : null;
    for (const mark of layers) {
      if (!visible(mark) || (mark.aiOnly && !canvas.classList.contains("drawing"))) continue;
      const fade = !mark.aiOnly && mark.fade && mark.id !== selected?.id ? Math.min(4, Math.floor((mark.end - mark.start - 1) / 2)) : 0;
      ctx.globalAlpha = fade ? Math.min(1, (frame - mark.start) / fade, (mark.end - frame) / fade) : 1;
      const current = preview(atFrame(mark));
      ctx.globalAlpha *= current.opacity ?? 1;
      draw(current);
    }
    ctx.globalAlpha = 1;
    if (draft) draw(draft);
    if (selected && visible(selected) && !draft) drawSelection(preview(selected));
    return;
  }
  if (!base.naturalWidth) return;
  const crop = layers.findLast(mark => mark.type === "crop");
  const shown = viewport;
  viewport = crop ? bounds(crop.a,crop.b) : {x:0,y:0,w:base.naturalWidth,h:base.naturalHeight};
  // After a crop, or undoing one, the selected area may lie outside the image.
  if (area && ["x","y","w","h"].some(key => viewport[key] !== shown[key])) {
    area = null;
    if (tool === "area") $("#status").textContent = hint();
  }
  if (canvas.width !== viewport.w) canvas.width = viewport.w;
  if (canvas.height !== viewport.h) canvas.height = viewport.h;
  ctx.clearRect(0,0,canvas.width,canvas.height);
  ctx.save(); ctx.translate(-viewport.x,-viewport.y);
  ctx.drawImage(base,0,0);
  for (const mark of layers) if (mark.type !== "crop" && !(busy && mark.aiOnly)) draw(preview(mark));
  if (draft) draw(draft);
  const selected = selectedMark();
  if (selected && !busy && !draft) drawSelection(dragEdit?.preview ?? widthPreview ?? selected);
  const part = draft?.type === "area" ? draft : area;
  if (part && part !== draft && !busy) draw(part);
  ctx.restore();
  const size = ({w,h}) => w+" × "+h;
  $("#dimensions").textContent = (part ? size(bounds(part.a,part.b))+" of " : "")+size(viewport)+" px";
  $("#undo").disabled = busy || !past.length;
  $("#redo").disabled = busy || !future.length;
}
function preview(mark) {
  return dragEdit?.original.id === mark.id ? dragEdit.preview : widthPreview?.id === mark.id ? widthPreview : mark;
}

function scheduleRender() {
  if (queued) return;
  queued = true;
  requestAnimationFrame(() => { queued = false; render(); });
}

function atFrame(mark) {
  return isVideo && mark ? pose(mark,frame,canvas.width,canvas.height) : mark;
}
function selectedMark() {
  return atFrame(layers.find(mark => mark.id === selectedId));
}
function commit(next) {
  if (isVideo) return video.commit(next, selectedId);
  revision++;
  past.push(layers);
  layers = next;
  future.length = 0;
  syncInspector();
  render();
}
function add(mark) {
  if (isVideo && mark.type === "crop") return video.crop(bounds(mark.a, mark.b));
  selectedId = mark.type === "crop" ? null : mark.id;
  commit([...layers, mark]);
  showOptions(selectedId !== null);
}
function replace(mark) {
  if (isVideo && mark.keys?.length) return video.key(mark);
  commit(layers.map(item => item.id === mark.id ? mark : item));
}
function changeHistory(redo) {
  if (busy || draft || dragEdit) return;
  const from = redo ? future : past;
  if (!from.length) return;
  (redo ? past : future).push(layers);
  revision++;
  layers = from.pop();
  if (!selectedMark()) selectedId = null;
  syncInspector();
  render();
}

function position(event) {
  const rect = canvas.getBoundingClientRect();
  const pixel = (offset, displayed, original) => Math.round(Math.min(1,Math.max(0,offset/displayed))*original);
  return { x:viewport.x+pixel(event.clientX-rect.left,rect.width,viewport.w),
    y:viewport.y+pixel(event.clientY-rect.top,rect.height,viewport.h) };
}
function arrowHeads(mark) {
  if (mark.ends === "none") return [];
  const tips = mark.ends === "both" ? [mark,{...mark,a:mark.b,b:mark.a}] : [mark];
  return tips.map(tip => {
    const [left,right] = arrowWings(tip);
    return [left,tip.b,right];
  });
}
// Build the filled silhouette in shaft coordinates, then rotate it into image space.
function arrowOutline({a,b,size,shape,ends,brush}) {
  // Only the plain line has silhouettes. A brushed arrow is a shaft and open heads.
  if (!shape || shape === "classic" || (brush && brush !== "fineliner")) return [];
  const dx=b.x-a.x, dy=b.y-a.y, length=Math.hypot(dx,dy);
  if (!length) return [];
  const double=ends === "both", headed=ends !== "none";
  const head=Math.min(size*6,length*(double ? .28 : .42));
  const wing=Math.min(size*2.7,head*.59);
  const shaft=Math.min(size*(shape === "tapered" ? .96 : .58),length*.12);
  const tail=shape === "tapered" ? shaft*.12 : shaft;
  const points=[];
  if (double) points.push([0,0],[head,wing],[head*.83,shaft],[length/2,tail]);
  else points.push([0,tail]);
  if (headed) points.push([length-head*.83,shaft],[length-head,wing],[length,0]);
  else points.push([length,shaft]);
  const upper=points.slice();
  for (const [x,y] of upper.reverse()) if (y!==0) points.push([x,-y]);
  return points.map(([x,y])=>({x:a.x+(x*dx-y*dy)/length,y:a.y+(x*dy+y*dx)/length}));
}

function nearPolygon(p,outline,tolerance) {
  let inside=false;
  for (let i=0,j=outline.length-1;i<outline.length;j=i++) {
    const a=outline[j], b=outline[i];
    if (segmentDistance(p,a,b)<=tolerance) return true;
    if ((a.y>p.y)!==(b.y>p.y) && p.x<(b.x-a.x)*(p.y-a.y)/(b.y-a.y)+a.x) inside=!inside;
  }
  return inside;
}

export function extent(mark) {
  const {a,b,size} = mark;
  if (mark.type === "step") {
    const r = size*3.5;
    return {x:a.x-r,y:a.y-r,w:r*2,h:r*2};
  }
  if (mark.type === "text") {
    const lines = mark.value.split("\n");
    ctx.save();
    ctx.font = '600 '+size*5+'px system-ui';
    let w = 0;
    for (const line of lines) w = Math.max(w,ctx.measureText(line).width);
    ctx.restore();
    return {x:a.x,y:a.y,w,h:lines.length*size*6};
  }
  if (mark.type === "pen" || mark.type === "arrow") {
    const outline = mark.type === "arrow" ? arrowOutline(mark) : [];
    const points = mark.type === "pen" ? [...mark.points,...(mark.points.length ? penShape(mark).tips : [])] : [b,...(outline.length ? outline : arrowHeads(mark).flat())];
    let left=a.x, right=a.x, top=a.y, bottom=a.y;
    for (const p of points) {
      left=Math.min(left,p.x); right=Math.max(right,p.x);
      top=Math.min(top,p.y); bottom=Math.max(bottom,p.y);
    }
    return {x:left,y:top,w:right-left,h:bottom-top};
  }
  return bounds(a,b);
}
function segmentDistance(p,a,b) {
  const dx=b.x-a.x, dy=b.y-a.y;
  const t=Math.max(0,Math.min(1,((p.x-a.x)*dx+(p.y-a.y)*dy)/(dx*dx+dy*dy || 1)));
  return Math.hypot(p.x-a.x-t*dx,p.y-a.y-t*dy);
}
function hitTest(mark,p,tolerance) {
  if (mark.type === "crop") return false;
  const {a,b} = mark;
  const reach = tolerance + mark.size/2;
  if (mark.type === "arrow") {
    const outline=arrowOutline(mark);
    if (outline.length) return nearPolygon(p,outline,tolerance);
    return segmentDistance(p,a,b)<=reach || arrowHeads(mark).some(([left,tip,right]) => segmentDistance(p,left,tip)<=reach || segmentDistance(p,tip,right)<=reach);
  }
  if (mark.type === "pen") {
    if (!mark.points.length) return Math.hypot(p.x-a.x,p.y-a.y)<=reach;
    ctx.save();
    ctx.resetTransform();
    const {filled,path,heads} = penShape(mark);
    ctx.lineWidth = 2*(filled ? tolerance : reach);
    ctx.lineCap = ctx.lineJoin = "round";
    const hit = (filled && ctx.isPointInPath(path,p.x,p.y)) || ctx.isPointInStroke(path,p.x,p.y) ||
      (heads !== null && ctx.isPointInStroke(heads,p.x,p.y));
    ctx.restore();
    return hit;
  }
  if (mark.type === "step") return Math.hypot(p.x-a.x,p.y-a.y)<=mark.size*3.5+tolerance;
  const {x,y,w,h}=extent(mark);
  if (p.x<x-reach || p.x>x+w+reach || p.y<y-reach || p.y>y+h+reach) return false;
  return mark.type !== "box" || Math.min(p.x-x,x+w-p.x,p.y-y,y+h-p.y)<=reach;
}
function pixelScale() {
  return canvas.width/canvas.getBoundingClientRect().width;
}
function pickMark(p,cycle) {
  const tolerance=5*pixelScale();
  const hits=layers.map(atFrame).filter(mark=>visible(mark) && hitTest(mark,p,tolerance)).reverse();
  if (!hits.length) return null;
  if (!cycle) return hits[0];
  return hits[(hits.findIndex(mark=>mark.id===selectedId)+1)%hits.length];
}
function handles(mark) {
  if (mark.type === "arrow") return {a:mark.a,b:mark.b};
  if (!["box","highlight","redact","text","step","pen"].includes(mark.type)) return {};
  const {x,y,w,h}=extent(mark);
  return {nw:{x,y},ne:{x:x+w,y},se:{x:x+w,y:y+h},sw:{x,y:y+h}};
}
function handleAt(mark,p) {
  const reach=7*pixelScale();
  for (const [key,pt] of Object.entries(handles(mark))) {
    if (Math.hypot(pt.x-p.x,pt.y-p.y)<=reach) return key;
  }
  return null;
}
function drawSelection(mark) {
  const scale=pixelScale(), {x,y,w,h}=extent(mark);
  ctx.save();
  ctx.lineWidth=scale;
  ctx.strokeStyle="#267adf"; ctx.fillStyle="white";
  ctx.setLineDash([4*scale,3*scale]);
  ctx.strokeRect(x-3*scale,y-3*scale,w+6*scale,h+6*scale);
  ctx.setLineDash([]);
  for (const pt of Object.values(handles(mark))) {
    ctx.beginPath(); ctx.arc(pt.x,pt.y,4*scale,0,Math.PI*2); ctx.fill(); ctx.stroke();
  }
  ctx.restore();
}
function transformMark({original,origin,handle},p) {
  let dx=p.x-origin.x, dy=p.y-origin.y;
  if (isVideo) {
    const points = handle ? [handles(original)[handle]] : [original.a, original.b, ...(original.points ?? [])];
    for (const point of points) {
      dx = Math.max(-point.x, Math.min(canvas.width-point.x, dx));
      dy = Math.max(-point.y, Math.min(canvas.height-point.y, dy));
    }
  }
  const shift=pt=>({x:pt.x+dx,y:pt.y+dy});
  if (handle === "a" || handle === "b") return {...original,[handle]:shift(original[handle])};
  if (handle) {
    const corners=handles(original);
    const opposite={nw:"se",ne:"sw",se:"nw",sw:"ne"};
    const fixed = corners[opposite[handle]], target = shift(corners[handle]);
    if (original.type === "text" || original.type === "step") {
      const {w,h} = extent(original);
      const factor = (Math.abs(target.x-fixed.x)*w + Math.abs(target.y-fixed.y)*h) / (w*w+h*h);
      const size = Math.max(1, Math.min(256, Math.round(original.size * factor)));
      const scale = size / original.size;
      const a = { x: Math.round(fixed.x+(original.a.x-fixed.x)*scale),
        y: Math.round(fixed.y+(original.a.y-fixed.y)*scale) };
      if (isVideo && (a.x < 0 || a.x > canvas.width || a.y < 0 || a.y > canvas.height)) return original;
      return {...original, a, b:a, size, weight:Math.max(1,Math.min(16,Math.round(original.weight*scale)))};
    }
    if (original.type === "pen") {
      const start = corners[handle];
      const stretch = (v,axis) => {
        const span = start[axis] - fixed[axis];
        return span ? Math.round(fixed[axis]+(v-fixed[axis])*(target[axis]-fixed[axis])/span) : v;
      };
      const resize = pt => ({x:stretch(pt.x,"x"),y:stretch(pt.y,"y")});
      const points = original.points.map(resize);
      const a = resize(original.a);
      // The handles of a stroke with an arrowhead lie around the arrowhead
      // too, which may reach past the frame. Scaling about such a corner can
      // carry the stroke's own points outside, where a video cannot keep them.
      if (isVideo && [a,...points].some(p => p.x < 0 || p.x > canvas.width || p.y < 0 || p.y > canvas.height)) return original;
      return {...original,a,b:points.at(-1) ?? a,points};
    }
    return {...original,a:fixed,b:target};
  }
  const moved = {...original,a:shift(original.a),b:shift(original.b)};
  if (original.points) moved.points=original.points.map(shift);
  return moved;
}
function hint() {
  return tool === "area" && area ? "Copying takes only this area · Click or press Escape to clear it" : instructions[tool];
}
function hasStroke(type) { return ["arrow","box","pen"].includes(type); }
function syncInspector() {
  const mark=selectedMark();
  const type=mark?.type ?? tool;
  const current=mark ?? toolSettings(type);
  widthPreview=undefined;
  $("#color").value=current.color;
  $("#size").value=String(current.weight);
  $("#weightValue").value=String(current.weight);
  const brush = current.brush ?? "fineliner";
  $("#brush").value=brush;
  $("#aiOnly").checked=!!mark?.aiOnly;
  if (document.activeElement!==$("#guideNote")) $("#guideNote").value=mark?.guideNote ?? "";
  $("#smooth").checked=Boolean(current.smooth);
  $("#lineStyle").value=current.style;
  $("#ends").value=current.ends;
  $("#shape").value=current.shape ?? "classic";
  const fields = {
    guideNote: !!mark?.aiOnly,
    aiOnly: !!mark && !["crop","redact"].includes(type),
    color: !mark?.aiOnly && !["crop","redact","select","area"].includes(type),
    size: !["crop","redact","highlight","select","area"].includes(type),
    shape: type === "arrow" && brush === "fineliner",
    brush: hasStroke(type),
    smooth: type === "pen",
    lineStyle: hasStroke(type) && (type === "pen" || brush === "fineliner" || brush === "pencil") && (type !== "arrow" || brush === "pencil" || $("#shape").value === "classic"),
    ends: type === "arrow" || type === "pen",
    numberValue: mark?.type === "step"
  };
  for (const [id, visible] of Object.entries(fields)) {
    document.getElementById(id).closest("label").hidden=!visible;
  }
  $("#layerActions").hidden=!mark;
  $("#editText").hidden=type!=="text";
  if (fields.numberValue) $("#numberValue").value=String(mark.number);
  $("#appearance").disabled=!mark && !Object.values(fields).some(Boolean);
  if ($("#appearance").disabled) showOptions(false);
  const drawable=layers.filter(item=>item.type!=="crop");
  $("#backward").disabled=drawable[0]?.id===mark?.id;
  $("#forward").disabled=drawable.at(-1)?.id===mark?.id;
  if (isVideo) video.inspect(canvas.classList.contains("drawing") ? mark : null, tool);
  else $("#status").textContent=!mark ? hint() : tool === "select" ? "Drag to move · Delete to remove" : "Press V to move · Delete to remove";
}
function setProperty(key,value) {
  if (busy || dragEdit || draft) return;
  const mark=selectedMark();
  if (Object.hasOwn(defaults,key)) {
    localStorage.setItem(preferencePrefix + (mark?.type ?? tool) + "." + key,JSON.stringify(value));
  }
  if (!mark) { syncInspector(); return; }
  if (mark[key]===value) return;
  const edited={...mark,[key]:value};
  if (key==="weight") edited.size=resized(mark,value);
  replace(edited);
}
function resized(mark, weight) {
  const size=mark.size*weight/mark.weight;
  return isVideo ? Math.min(256, Math.max(1, Math.round(size))) : size;
}
$("#aiOnly").onchange=event=>{
  // A guide applies to the entire mark, even between keyframes.
  if (!selectedMark() || busy || dragEdit || draft) return;
  commit(layers.map(m => m.id === selectedId ? {...m,aiOnly:event.target.checked,guideNote:""} : m));
};
$("#guideNote").onkeydown=event=>{
  if (event.key==="Enter") event.target.blur();
};
window.addEventListener("blur",()=>$("#guideNote").blur());
$("#guideNote").onchange=event=>{
  if (!selectedMark()?.aiOnly || busy || dragEdit || draft) return;
  commit(layers.map(m => m.id===selectedId ? {...m,guideNote:event.target.value} : m));
};
$("#color").onchange=event=>setProperty("color",event.target.value);
$("#size").oninput=event=>{
  const weight=Number(event.target.value);
  $("#weightValue").value=String(weight);
  const mark=selectedMark();
  if (mark) {
    widthPreview={...mark,weight,size:resized(mark,weight)};
    render();
  }
};
$("#size").onchange=event=>{
  widthPreview=undefined;
  setProperty("weight",Number(event.target.value));
  render();
};
$("#shape").onchange=event=>setProperty("shape",event.target.value);
$("#smooth").onchange=event=>setProperty("smooth",event.target.checked);
$("#brush").onchange=event=>setProperty("brush",event.target.value);
$("#lineStyle").onchange=event=>setProperty("style",event.target.value);
$("#ends").onchange=event=>setProperty("ends",event.target.value);
$("#numberValue").onchange=event=>{
  const n=event.target.valueAsNumber;
  if (Number.isSafeInteger(n) && n>=1) setProperty("number",n);
  else syncInspector();
};
function removeSelected() {
  if (!selectedMark() || busy || dragEdit || draft) return;
  const next=layers.filter(mark=>mark.id!==selectedId);
  selectedId=null;
  commit(next);
}
function reorder(direction) {
  if (busy || dragEdit || draft) return;
  const index=layers.findIndex(mark=>mark.id===selectedId);
  if (index<0) return;
  let other=index+direction;
  while (layers[other]?.type==="crop") other+=direction;
  if (!layers[other]) return;
  const next=layers.slice();
  [next[index],next[other]]=[next[other],next[index]];
  commit(next);
}
$("#remove").onclick=removeSelected;
$("#backward").onclick=()=>reorder(-1);
$("#forward").onclick=()=>reorder(1);
$("#editText").onclick=()=>{
  showOptions(false);
  openText(selectedMark());
};
document.addEventListener("keydown",event=>{
  if (isVideo && (!canvas.classList.contains("drawing") || event.target.closest("#clipMenu"))) return;
  if (busy || document.querySelector("dialog[open]") || typing(event.target) || event.metaKey || event.ctrlKey || event.altKey) return;
  // In a menu a letter chooses an entry.
  if (event.target.matches("select") && event.key.length === 1) return;
  if (event.key==="Escape" && (draft || dragEdit)) {
    cancelGesture();
    event.stopImmediatePropagation();
    return;
  }
  if (event.key==="Escape" && $("#options").hidden && !isVideo) {
    if (selectedMark()) selectedId=null;
    else area=null;
    syncInspector(); render();
  } else if (event.key==="Delete" || event.key==="Backspace") {
    if (isVideo && !selectedMark()) return;
    event.preventDefault(); removeSelected();
  } else if (event.key.toLowerCase()==="v" && !draft && !dragEdit) {
    activateTool("select"); syncInspector(); render();
  }
});

function markAt(point) {
  // Keep marks legible at fit-to-window zoom, while storing source-pixel coordinates.
  const scale = pixelScale();
  const settings = toolSettings(tool);
  const size = settings.weight*scale;
  return {id:nextId++, type:tool, a:point, b:point, ...settings,
    size:isVideo ? Math.min(256,Math.max(1,Math.round(size))) : size, ...video?.timing(tool)};
}

function activateTool(next) {
  tool = next;
  canvas.classList.toggle("selecting", next === "select");
  for (const button of document.querySelectorAll("[data-tool]")) {
    button.setAttribute("aria-pressed", String(button.dataset.tool === next));
  }
  if (!isVideo) $("#status").textContent = hint();
}
for (const button of document.querySelectorAll("[data-tool]")) {
  button.onclick = () => {
    if (draft || dragEdit || busy) return;
    selectedId = null;
    activateTool(button.dataset.tool);
    syncInspector();
    showOptions(!$("#appearance").disabled);
    render();
  };
}

canvas.onpointerdown = event => {
  if (busy || !viewport || draft || dragEdit || event.button !== 0) return;
  event.preventDefault();
  // A field of the palette keeps what was typed when it loses the focus, and
  // a press on the canvas does not take the focus from it. It is taken here,
  // while the mark the text was typed for is still the selected one.
  if (options.contains(document.activeElement)) document.activeElement.blur();
  const point = position(event);
  pointer = event.pointerId;
  canvas.setPointerCapture(pointer);
  const selected = selectedMark();
  const handle = !event.altKey && !event.shiftKey && selected && visible(selected) && handleAt(selected,point);
  // A drawing tool draws over existing marks, so touching strokes never grab
  // one another. Only the selected mark's handles and Alt-click still pick.
  const picking = tool === "select" || event.altKey;
  const hit = tool !== "crop" && !event.shiftKey && (handle ? selected : picking && pickMark(point,event.altKey));
  if (hit) {
    selectedId = hit.id;
    dragEdit = {original:hit, preview:hit, origin:point, handle};
    syncInspector(); render();
    return;
  }
  selectedId = null;
  syncInspector();
  if (tool === "select") { render(); return; }
  if (isVideo && tool !== "crop" && layers.length >= 32) {
    video.error("A video can have up to 32 annotations.");
    render();
    return;
  }
  const mark = markAt(point);
  if (tool === "step") {
    mark.number = layers.reduce((max,m) => Math.max(max,m.number ?? 0),0)+1;
    if (!Number.isSafeInteger(mark.number)) mark.number = 1;
    add(mark); return;
  }
  if (tool === "text") { openText(mark); render(); return; }
  draft = mark;
  if (tool === "pen") draft.points = [];
  render();
};
function extend(point) {
  if (dragEdit) {
    dragEdit.preview = transformMark(dragEdit, point);
  } else {
    if (draft.type === "pen" && (point.x !== draft.b.x || point.y !== draft.b.y)) {
      if (isVideo && draft.points.length >= 2047) draft.points[2046] = point;
      else draft.points.push(point);
    }
    draft.b = point;
  }
}
canvas.onpointermove = event => {
  if ((!draft && !dragEdit) || event.pointerId !== pointer) return;
  // The canvas owns pointer capture, so CSS :hover cannot detect this crossing.
  if (!options.hidden) {
    const r = options.getBoundingClientRect();
    const over = event.clientX >= r.left && event.clientX < r.right &&
      event.clientY >= r.top && event.clientY < r.bottom;
    options.classList.toggle("drawing-through", over);
  }
  extend(position(event)); scheduleRender();
};
canvas.onpointerup = event => {
  if ((!draft && !dragEdit) || event.pointerId !== pointer) return;
  options.classList.remove("drawing-through");
  const end = position(event);
  if (dragEdit) {
    const edit = dragEdit;
    dragEdit = null;
    const transformed = transformMark(edit,end);
    const collapsed = edit.handle && !["text","step","pen"].includes(transformed.type) && (transformed.a.x === transformed.b.x && transformed.a.y === transformed.b.y ||
      transformed.type !== "arrow" && (transformed.a.x === transformed.b.x || transformed.a.y === transformed.b.y));
    if (!collapsed && (end.x !== edit.origin.x || end.y !== edit.origin.y)) replace(transformed);
    else render();
    showOptions(true);
    return;
  }
  if (end.x !== draft.b.x || end.y !== draft.b.y) extend(end);
  const mark = draft;
  draft = null;
  const r = bounds(mark.a,mark.b);
  if (mark.type === "area") {
    // A click takes the selection away, also when the pointer slips a little.
    area = r.w && r.h && Math.max(r.w,r.h) >= 4*pixelScale() ? mark : null;
    syncInspector(); render();
    return;
  }
  if (mark.type === "pen" || (mark.type === "arrow" ? r.w || r.h : r.w && r.h)) add(mark);
  else render();
};
function cancelGesture() {
  draft = null; dragEdit = null;
  options.classList.remove("drawing-through");
  render();
}
canvas.onlostpointercapture = canvas.onpointercancel = event => {
  if (event.pointerId === pointer && (draft || dragEdit)) cancelGesture();
};
window.addEventListener("blur", () => {
  if (draft || dragEdit) cancelGesture();
});
function openText(mark) {
  textPoint = mark;
  $("#caption").value = mark.value ?? "";
  $("#confirmText").textContent = mark.value ? "Apply" : "Add text";
  $("#entry").returnValue = "";
  $("#entry").showModal(); $("#caption").focus();
}
canvas.ondblclick = () => {
  if (selectedMark()?.type === "text" && !$("#entry").open) openText(selectedMark());
};
$("#entry form").onsubmit = event => {
  event.preventDefault();
  const value = $("#caption").value.trim();
  if (value && value !== textPoint.value) {
    const updated = {...textPoint,value};
    if (layers.some(m => m.id === updated.id)) replace(updated);
    else add(updated);
  }
  $("#entry").close();
  textPoint = null;
};
$("#cancelText").onclick = () => $("#entry").close();

function cut({a,b}) {
  const {x,y,w,h} = bounds(a,b);
  const piece = document.createElement("canvas");
  piece.width = w; piece.height = h;
  piece.getContext("2d").drawImage(canvas,viewport.x-x,viewport.y-y);
  return piece;
}
function allowExports(allowed) {
  for (const id of ["#copy","#copyClose","#save"]) $(id).disabled = !allowed;
}
async function exportImage(action) {
  if (busy || draft || dragEdit || !viewport) return;
  busy = true;
  exportStatus = "pending";
  allowExports(false);
  try {
    render();
    const part = action === "save" ? null : area;
    const image = part ? cut(part) : canvas;
    const blob = await new Promise((resolve,reject) => image.toBlob(value => value ? resolve(value) : reject(Error("Could not encode PNG.")),"image/png"));
    const result = await invoke("export_image",await blob.arrayBuffer(),{headers:{"x-splice-action":action,"x-splice-part":String(!!part)}});
    exportStatus = result ? "saved" : "canceled";
    $("#status").textContent = result || hint();
  } catch (err) {
    exportStatus = "failed";
    $("#status").textContent = String(err);
  } finally {
    busy = false;
    allowExports(true);
    render();
  }
}
if (!isVideo) {
  $("#undo").onclick = () => changeHistory(false);
  $("#redo").onclick = () => changeHistory(true);
  $("#copy").onclick = () => exportImage("copy");
  $("#copyClose").onclick = () => exportImage("copy-close");
  $("#save").onclick = () => exportImage("save");
}
document.addEventListener("keydown",event => {
  // In a field that takes text these keys are the field's own.
  if (isVideo || document.querySelector("dialog[open]") || typing(event.target) || !(event.metaKey || event.ctrlKey)) return;
  switch (event.key.toLowerCase()) {
    case "z": event.preventDefault(); changeHistory(event.shiftKey); break;
    case "y": event.preventDefault(); changeHistory(true); break;
    case "c": event.preventDefault(); exportImage(event.shiftKey ? "copy-close" : "copy"); break;
    case "s": event.preventDefault(); exportImage("save"); break;
  }
});

if (!isVideo) (async () => {
  let url;
  try {
    const bytes = await invoke("editor_image");
    url = URL.createObjectURL(new Blob([bytes],{type:"image/png"}));
    base.src = url; await base.decode();
    render(); canvas.hidden = false;
    connectAgent({
      state:()=>({width:base.naturalWidth,height:base.naturalHeight,revision,exportStatus,
        annotations:layers.filter(m=>m.type!=="crop"),selectedId,
        crop:{x:viewport.x,y:viewport.y,width:viewport.w,height:viewport.h},
        undo:!!past.length,redo:!!future.length}),
      busy:()=>busy || draft || dragEdit || widthPreview,
      error:e=>{ $("#status").textContent = String(e); },
      nextId:()=>nextId,
      history:action=>changeHistory(action==="redo"),
      export:()=>exportImage("save"),
      paint(ctx,at,overlays) {
        ctx.drawImage(base,0,0);
        if (overlays!=="none") for (const mark of layers) {
          if (mark.type!=="crop" && (!mark.aiOnly || overlays==="all")) draw(mark,ctx);
        }
      },
      commit(result) {
        selectedId = result.id ?? null;
        if (result.id===nextId) nextId++;
        commit([...layers.filter(m=>m.type==="crop"),...result.layers]);
      },
      crop(rect) {
        const next = layers.filter(m=>m.type!=="crop");
        if (rect) {
          const {x,y,width,height} = rect;
          next.push({id:nextId++,type:"crop",a:{x,y},b:{x:x+width,y:y+height}});
        }
        selectedId = null;
        commit(next);
      }
    });
    syncInspector();
    allowExports(true);
  } catch (error) {
    $("#status").textContent = String(error);
  } finally {
    if (url) URL.revokeObjectURL(url);
  }
})();

function showOptions(open) {
  const visible=open && !$("#appearance").disabled;
  options.hidden=!visible;
  if (!visible) options.classList.remove("drawing-through");
  $("#appearance").setAttribute("aria-expanded",String(visible));
}
$("#appearance").onclick=()=>showOptions($("#options").hidden);
document.addEventListener("keydown",event=>{
  if (event.key==="Escape" && !$("#options").hidden && !document.querySelector("dialog[open]")) {
    event.preventDefault();
    showOptions(false);
    $("#appearance").focus();
  }
});
