import { getStroke } from "perfect-freehand";

// A broad nib leaves an elliptical footprint. Draw with a round nib in
// stretched, nib-aligned coordinates, then map the outline back to the image.
window.inkOutline = function inkOutline(mark) {
  const broad = mark.brush === "calligraphy";
  const fountain = mark.brush === "fountain";
  const angled = broad || fountain;
  const angle = fountain ? -Math.PI/4 : -Math.PI/6;
  const cos = Math.cos(angle), sin = Math.sin(angle);
  const aspect = fountain ? .62 : .28;
  const samples = [mark.a,...mark.points].map(({x,y}) => angled
    ? [x*cos+y*sin, (y*cos-x*sin)/aspect]
    : [x,y]);
  let taper = 0;
  if (!broad) {
    // Leave a full-width center even on a short dash.
    for (let i = 1; i < samples.length && taper < mark.size; i++) {
      taper += Math.hypot(samples[i][0]-samples[i-1][0],samples[i][1]-samples[i-1][1]) / 4;
    }
    // A dash is too short to taper like a whole stroke without thinning to a hairline.
    taper = Math.min(taper,mark.size) * (mark.taper ?? 1);
  }
  const outline = getStroke(samples, {
    size: mark.size * (broad ? 1.6 : 1.25),
    thinning: broad ? 0 : fountain ? .33 : .65,
    streamline: mark.smooth ? .48 : 0,
    smoothing: mark.smooth ? .32 : 0,
    start: { taper },
    end: { taper: taper * 1.6 },
    last: true
  });
  const path = new Path2D();
  const edge = outline.map(([u,v]) => angled
    ? [u*cos-v*aspect*sin, u*sin+v*aspect*cos]
    : [u,v]);
  if (!edge.length) return path;
  let previous = edge.at(-1);
  for (const [i,point] of edge.entries()) {
    if (mark.smooth) {
      // Round the outline in image space, after restoring the nib angle.
      const x = (previous[0]+point[0])/2, y = (previous[1]+point[1])/2;
      if (i === 0) path.moveTo(x,y);
      else path.quadraticCurveTo(previous[0],previous[1],x,y);
    } else if (i === 0) path.moveTo(...point);
    else path.lineTo(...point);
    previous = point;
  }
  if (mark.smooth) {
    path.quadraticCurveTo(previous[0],previous[1],(previous[0]+edge[0][0])/2,(previous[1]+edge[0][1])/2);
  }
  path.closePath();
  return path;
};
