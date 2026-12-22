// Selections use physical source pixels. Both edges must be even so the
// H.264 encoder never adds a row or column to the chosen aspect ratio.
const unit = format => format === "short" ? [18, 32] : [32, 18];

export function frameSize(format, width, height) {
  const [w, h] = unit(format);
  const steps = Math.floor(Math.min(width / w, height / h));
  return { width: steps * w, height: steps * h };
}

export function positionFrame(size, x, y, display) {
  return {
    x: Math.max(0, Math.min(Math.round(x), display.width - size.width)),
    y: Math.max(0, Math.min(Math.round(y), display.height - size.height)),
    width: size.width, height: size.height
  };
}

// Drag a corner about its opposite corner. Project the pointer onto the
// aspect diagonal, limiting the resulting frame to the display.
export function stretchFrame(format, anchor, end, display, corner = "") {
  const west = corner ? corner.includes("w") : end.x < anchor.x;
  const north = corner ? corner.includes("n") : end.y < anchor.y;
  const dx = (end.x - anchor.x) * (west ? -1 : 1);
  const dy = (end.y - anchor.y) * (north ? -1 : 1);
  const [w, h] = unit(format);
  const steps = Math.max(1, Math.round((w * dx + h * dy) / (w * w + h * h)));
  const size = frameSize(format,
    Math.min(steps * w, west ? anchor.x : display.width - anchor.x),
    Math.min(steps * h, north ? anchor.y : display.height - anchor.y));
  if (!size.width) return null;
  return positionFrame(size, west ? anchor.x - size.width : anchor.x,
    north ? anchor.y - size.height : anchor.y, display);
}
