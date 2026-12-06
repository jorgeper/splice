import { getStroke } from "perfect-freehand";

// A broad nib leaves an elliptical footprint. Draw with a round nib in
// stretched, nib-aligned coordinates, then map the outline back to the image.
window.inkOutline = function inkOutline(mark) {
  const broad = mark.brush === "calligraphy";
  const angle = -Math.PI / 6;
  const cos = Math.cos(angle), sin = Math.sin(angle);
  const aspect = 0.28;
  const samples = [mark.a,...mark.points].map(({x,y}) => broad
    ? [x*cos+y*sin, (y*cos-x*sin)/aspect]
    : [x,y]);
  let taper = 0;
  if (!broad) {
    // Leave a full-width center even on a short dash.
    for (let i = 1; i < samples.length && taper < mark.size; i++) {
      taper += Math.hypot(samples[i][0]-samples[i-1][0],samples[i][1]-samples[i-1][1]) / 4;
    }
    taper = Math.min(taper,mark.size);
  }
  const outline = getStroke(samples, {
    size: mark.size * (broad ? 1.6 : 1.25),
    thinning: broad ? 0 : 0.65,
    streamline: 0.22,
    smoothing: 0.58,
    start: { taper },
    end: { taper: taper * 1.6 },
    last: true
  });
  const path = new Path2D();
  for (const [i, [u,v]] of outline.entries()) {
    const x = broad ? u*cos-v*aspect*sin : u;
    const y = broad ? u*sin+v*aspect*cos : v;
    if (i === 0) path.moveTo(x,y);
    else path.lineTo(x,y);
  }
  path.closePath();
  return path;
};
