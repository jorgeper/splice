import { draw, extent } from "./editor.js";

// The original project format stores point pairs. Keep it readable while
// editing with the same mark model and brush settings as the photo editor.
export function readMark(saved, index) {
  const {tool, start, end, size, color, text, fade, appearance} = saved;
  const [a, ...points] = saved.points.map(([x,y]) => ({x,y}));
  const mark = {
    id:index+1, type:tool, a, b:points.at(-1) ?? a, start, end, size, color,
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
  const {type, a, b, start, end, size, color, fade, weight, style, smooth, shape, brush, ends, number} = mark;
  const points = type === "pen" ? [a,...mark.points] : ["text","step"].includes(type) ? [a] : [a,b];
  return {tool:type, start, end, size, color, text:mark.value ?? "", fade,
    points:points.map(p => [p.x,p.y]), appearance:{weight, style, smooth, shape, brush, ends, number}};
}

export async function layers(marks, width, height) {
  const canvas = document.createElement("canvas");
  const ctx = canvas.getContext("2d");
  const images = [];
  for (const mark of marks) {
    const box = extent(mark);
    const pad = mark.size * 2;
    // Align the patch origin to the chroma grid and allow for the ink edge.
    const x = Math.max(0, Math.floor((box.x - pad) / 2) * 2);
    const y = Math.max(0, Math.floor((box.y - pad) / 2) * 2);
    canvas.width = Math.min(width, Math.ceil(box.x + box.w + pad)) - x;
    canvas.height = Math.min(height, Math.ceil(box.y + box.h + pad)) - y;
    ctx.translate(-x, -y);
    draw(mark, ctx);
    const blob = await new Promise(resolve => canvas.toBlob(resolve));
    if (!blob) throw new Error("Could not render the annotation.");
    images.push({ x, y, png: Array.from(new Uint8Array(await blob.arrayBuffer())) });
  }
  return images;
}
