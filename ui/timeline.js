export const length = clips => clips.reduce((sum, clip) => sum + clip.end - clip.start, 0);

// The time to seek a video to for it to show frame `n`: the middle of the
// frame. The web view cuts a time down to whole millionths of a second and
// shows the last frame that starts at or before it. The start of a frame, n
// / fps, then falls just short for a third of all frames at 30 and 60 fps:
// the picture was the frame before the playhead.
export function frameTime(n, fps) {
  return (n + .5) / fps;
}

// A cut changes the timeline, never the frame numbers in the source files.
export function locate(clips, frame) {
  let offset = 0;
  for (const [index, clip] of clips.entries()) {
    const end = offset + clip.end - clip.start;
    if (frame < end || index === clips.length - 1) {
      return { index, clip, offset, end, source: clip.start + Math.min(frame, end - 1) - offset };
    }
    offset = end;
  }
}

export function slice(clips, from, to) {
  const result = [];
  let offset = 0;
  for (const clip of clips) {
    const end = offset + clip.end - clip.start;
    if (offset < to && end > from) {
      const start = clip.start + Math.max(0, from - offset);
      result.push({ ...clip, start, end: clip.start + Math.min(to, end) - offset });
    }
    offset = end;
  }
  return result;
}

export function remove(clips, from, to) {
  return [...slice(clips, 0, from), ...slice(clips, to, length(clips))];
}

import { geometry, pose } from "./motion.js";

// Annotations use edited time. A ripple delete collapses both boundaries into
// one instant, while keeping a range moves its first frame to zero.
export function cutAnnotations(marks, from, to, keep, width, height) {
  const map = t => keep ? Math.min(to, Math.max(from, t)) - from
    : t - Math.min(to - from, Math.max(0, t - from));
  return marks.map(mark => {
    const start = map(mark.start), end = map(mark.end);
    const result = {...mark,start,end};
    if (mark.keys?.length && start < end) {
      const keys = mark.keys.slice();
      for (const at of keep ? [from,to-1] : [from-1,to]) {
        if (at < mark.start || at >= mark.end || keys.some(k=>k.at===at)) continue;
        keys.push({ ...geometry(pose(mark,at,width,height)), at, ease:"linear" });
      }
      result.keys = keys.filter(k => (k.at >= from && k.at < to) === keep)
        .map(k => ({...k,at:map(k.at)})).sort((a,b)=>a.at-b.at);
    }
    return result;
  }).filter(mark => mark.start < mark.end);
}

export const fullCrop = { left: 0, top: 0, right: 100, bottom: 100 };
const clamp = (value, min, max) => Math.max(min, Math.min(max, value));

export function dragTiming(mark, edge, delta, total) {
  if (edge === "start") return { ...mark, start: clamp(mark.start + delta, 0, mark.end - 1) };
  if (edge === "end") return { ...mark, end: clamp(mark.end + delta, mark.start + 1, total) };
  const shift = clamp(delta, -mark.start, total - mark.end);
  return { ...mark, start: mark.start + shift, end: mark.end + shift };
}

export function cameraBox(edit, w, h) {
  const { left, top, right, bottom } = edit.crop;
  const full = Math.min(w, h * 16 / 9) * edit.size / 100;
  const width = full * (right - left) / 100;
  const height = full * 9 / 16 * (bottom - top) / 100;
  return { width, height, full, x: (w - width) * edit.x / 100, y: (h - height) * edit.y / 100 };
}

export function dragCamera(edit, w, h, handle, cropping, dx, dy) {
  const before = cameraBox(edit, w, h);
  const next = { ...edit, crop: { ...edit.crop } };
  const west = handle.includes("w"), north = handle.includes("n");
  if (handle && cropping) {
    const c = next.crop;
    const x = Math.round(dx / before.full * 100);
    const y = Math.round(dy / (before.full * 9 / 16) * 100);
    if (west) c.left = clamp(c.left + x, 0, c.right - 15);
    if (north) c.top = clamp(c.top + y, 0, c.bottom - 15);
    if (handle.includes("e")) c.right = clamp(c.right + x, c.left + 15, 100);
    if (handle.includes("s")) c.bottom = clamp(c.bottom + y, c.top + 15, 100);
  } else if (handle) {
    const { width, height } = before;
    const factor = ((west ? -dx : dx) * width + (north ? -dy : dy) * height) / (width ** 2 + height ** 2);
    next.size = clamp(Math.round(edit.size * (1 + factor)), 10, 75);
  }
  const after = cameraBox(next, w, h);
  const x = before.x + (!handle ? dx : west ? before.width - after.width : 0);
  const y = before.y + (!handle ? dy : north ? before.height - after.height : 0);
  next.x = clamp(Math.round(100 * x / (w - after.width)), 0, 100);
  next.y = clamp(Math.round(100 * y / (h - after.height)), 0, 100);
  return next;
}
