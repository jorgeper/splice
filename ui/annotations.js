function draw(ctx, mark, alpha = 1) {
  const { tool, size, color, text } = mark;
  const points = mark.points.map(([x, y]) => ({ x, y }));
  const a = points[0], b = points.at(-1);
  ctx.save();
  ctx.globalAlpha = alpha;
  ctx.strokeStyle = ctx.fillStyle = color;
  ctx.lineJoin = ctx.lineCap = "round";
  ctx.lineWidth = size;
  if (tool === "text") {
    drawCaption(ctx, a, size, text);
  } else if (tool === "box") {
    ctx.strokeRect(a.x, a.y, b.x - a.x, b.y - a.y);
  } else if (tool === "arrow") {
    const [left, right] = arrowWings({ a, b, size });
    ctx.beginPath();
    ctx.moveTo(a.x, a.y);
    ctx.lineTo(b.x, b.y);
    ctx.moveTo(left.x, left.y);
    ctx.lineTo(b.x, b.y);
    ctx.lineTo(right.x, right.y);
    ctx.stroke();
  } else {
    ctx.fill(window.inkOutline({ a, points: points.slice(1), size, smooth: true }));
  }
  ctx.restore();
}

export function paintMarks(canvas, marks, frame, selected) {
  const ctx = canvas.getContext("2d");
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  for (const mark of marks) {
    if (frame < mark.start || frame >= mark.end) continue;
    const fade = mark.fade && mark !== selected ? Math.min(4, Math.floor((mark.end - mark.start - 1) / 2)) : 0;
    draw(ctx, mark, fade ? Math.min(1, (frame - mark.start) / fade, (mark.end - frame) / fade) : 1);
  }
}

export async function layers(marks, width, height) {
  const canvas = document.createElement("canvas");
  const ctx = canvas.getContext("2d");
  const images = [];
  for (const mark of marks) {
    const xs = mark.points.map(p => p[0]), ys = mark.points.map(p => p[1]);
    const pad = mark.size * 6;
    // Keep patches even-aligned for YUV video, with room for arrow heads and ink.
    const x = Math.max(0, Math.floor((Math.min(...xs) - pad) / 2) * 2);
    const y = Math.max(0, Math.floor((Math.min(...ys) - pad) / 2) * 2);
    canvas.width = (mark.tool === "text" ? width : Math.min(width, Math.max(...xs) + pad)) - x;
    canvas.height = Math.min(height, Math.max(...ys) + pad * mark.text.split("\n").length) - y;
    ctx.translate(-x, -y);
    draw(ctx, mark);
    const blob = await new Promise(resolve => canvas.toBlob(resolve));
    if (!blob) throw new Error("Could not render the annotation.");
    images.push({ x, y, png: Array.from(new Uint8Array(await blob.arrayBuffer())) });
  }
  return images;
}

export function drawOn(canvas, begin, complete) {
  let gesture;
  function point(event) {
    const r = canvas.getBoundingClientRect();
    return [
      Math.max(0, Math.min(canvas.width, Math.round((event.clientX - r.left) * canvas.width / r.width))),
      Math.max(0, Math.min(canvas.height, Math.round((event.clientY - r.top) * canvas.height / r.height)))
    ];
  }
  canvas.onpointerdown = event => {
    if (event.button !== 0 || gesture) return;
    const origin = point(event);
    const mark = begin(origin);
    if (!mark) return;
    gesture = { origin, mark, points: mark.points };
    canvas.setPointerCapture(event.pointerId);
  };
  canvas.onpointermove = event => {
    if (!gesture) return;
    const { mark, points, origin } = gesture;
    const p = point(event);
    if (mark.moving) {
      const dx = p[0] - origin[0], dy = p[1] - origin[1];
      const moved = points.map(([x, y]) => [x + dx, y + dy]);
      if (moved.every(([x, y]) => x >= 0 && y >= 0 && x <= canvas.width && y <= canvas.height)) mark.points = moved;
    } else if (mark.tool === "pen") {
      if (points.length < 2048) points.push(p);
    } else {
      mark.points[1] = p;
    }
    complete(mark, true);
  };
  canvas.onpointerup = event => {
    if (!gesture) return;
    canvas.onpointermove(event);
    const { mark } = gesture;
    gesture = null;
    const [a, b] = mark.points;
    const empty = (mark.tool === "arrow" || mark.tool === "box") && a[0] === b[0] && a[1] === b[1];
    complete(empty ? null : mark, false);
  };
  canvas.onlostpointercapture = () => {
    if (gesture) complete(null, false);
    gesture = null;
  };
}
