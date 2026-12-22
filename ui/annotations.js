import { pose, geometry } from "./motion.js";
import { draw, extent } from "./editor.js";

// The original project format stores point pairs. Keep it readable while
// editing with the same mark model and brush settings as the photo editor.
export function readMark(saved, index) {
  const {tool, start, end, size, color, text, fade, appearance} = saved;
  const [a, ...points] = saved.points.map(([x,y]) => ({x,y}));
  const mark = {
    aiOnly:!!saved.aiOnly, guideNote:saved.guideNote ?? "", keys:saved.keys ?? [], id:index+1, type:tool, a, b:points.at(-1) ?? a, start, end, size, color,
    fade: tool !== "redact" && fade,
    weight:Math.min(16,size), style:"solid", smooth:true, shape:"classic",
    brush:tool === "pen" ? "ink" : "fineliner", ends:tool === "arrow" ? "tip" : "none",
    ...appearance
  };
  if (tool === "pen") mark.points = points;
  if (tool === "text") mark.value = text;
  return mark;
}

export function saveMark(mark) {
  const {type, start, end, fade, weight, style, smooth, shape, brush, ends, number} = mark;
  const {size,color,points} = geometry(mark);
  return {aiOnly:!!mark.aiOnly, guideNote:mark.guideNote ?? "", tool:type, start, end, size, color, text:mark.value ?? "", fade, keys:mark.keys ?? [],
    points, appearance:{weight, style, smooth, shape, brush, ends, number}};
}

export async function asset(slot, append, bytes) {
  const chunk = new Uint8Array(bytes.length+2);
  chunk.set([slot,Number(append)]);
  chunk.set(bytes,2);
  await window.__TAURI__.core.invoke("project_asset",chunk);
}

export async function layers(marks, width, height, progress) {
  const canvas = document.createElement("canvas");
  const ctx = canvas.getContext("2d");
  const images = [];
  for (const [i,mark] of marks.filter(m => !m.aiOnly).entries()) {
    const animated = !!mark.keys?.length;
    const count = animated ? mark.end-mark.start : 1;
    // A moving patch needs a fixed origin and dimensions across frames.
    let x = width, y = height, right = 0, bottom = 0;
    for (let n=0; n<count; n++) {
      const current = pose(mark,mark.start+n,width,height);
      const box = extent(current);
      const pad = current.size*2;
      x = Math.min(x, Math.max(0, Math.floor((box.x-pad)/2)*2));
      y = Math.min(y, Math.max(0, Math.floor((box.y-pad)/2)*2));
      right = Math.max(right, Math.min(width, Math.ceil(box.x+box.w+pad)));
      bottom = Math.max(bottom, Math.min(height, Math.ceil(box.y+box.h+pad)));
    }
    canvas.width = right-x;
    canvas.height = bottom-y;
    ctx.translate(-x,-y);
    const layer = { x,y,png:[] };
    for (let n=0; n<count; n++) {
      const current = pose(mark,mark.start+n,width,height);
      ctx.clearRect(x,y,canvas.width,canvas.height);
      ctx.globalAlpha = current.opacity ?? 1;
      draw(current, ctx);
      const blob = await new Promise(resolve => canvas.toBlob(resolve));
      if (!blob) throw new Error("Could not render the annotation.");
      const bytes = new Uint8Array(await blob.arrayBuffer());
      if (animated) {
        if (!(n%10)) progress("Animating layer "+(i+1)+" · "+Math.floor(100*n/count)+"%");
        await asset(i,n>0,bytes);
      } else layer.png = Array.from(bytes);
    }
    images.push(layer);
  }
  return images;
}
