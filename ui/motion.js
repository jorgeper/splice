export const curves = {
  linear:"Linear", smooth:"Ease in & out", in:"Ease in", out:"Ease out", sine:"Sine",
  spring:"Elastic", bounce:"Bounce", back:"Overshoot", arcUp:"Arc up", arcDown:"Arc down",
  fade:"Fade through", hold:"Hold"
};

function ease(kind, t) {
  switch (kind) {
    case "smooth": return t*t*(3-2*t);
    case "in": return t**3;
    case "out": return 1-(1-t)**3;
    case "sine": return (1-Math.cos(Math.PI*t))/2;
    case "spring": return 1-2**(-8*t)*Math.cos(4.5*Math.PI*t);
    case "back": return 1 + (t-1)**2*(2.7*t-1);
    case "bounce": {
      if (t < 1/2.75) return 7.5625*t*t;
      if (t < 2/2.75) return 7.5625*(t-1.5/2.75)**2+.75;
      if (t < 2.5/2.75) return 7.5625*(t-2.25/2.75)**2+.9375;
      return 7.5625*(t-2.625/2.75)**2+.984375;
    }
    case "hold": return 0;
    default: return t;
  }
}

export function geometry(mark) {
  const {a,b,type,size,weight,color} = mark;
  const points = type === "pen" ? [a,...mark.points] : ["text","step"].includes(type) ? [a] : [a,b];
  return { points:points.map(p => [p.x,p.y]), size, weight, color };
}

export function keyAt(mark, at, ease) {
  const keys = mark.keys?.slice() ?? [];
  if (!keys.length && at > mark.start) keys.push({ ...geometry(mark), at:mark.start, ease:"linear" });
  const key = { ...geometry(mark), at, ease };
  const index = keys.findIndex(k => k.at === at);
  if (index < 0) keys.push(key);
  else keys[index] = key;
  return keys.sort((a,b) => a.at-b.at);
}

// The destination key owns the incoming motion. Interpolate every pen vertex
// as well as shape handles, caption size, stroke width and color.
export function pose(mark, frame, width, height) {
  const keys = mark.keys;
  if (!keys?.length) return mark;
  const left = keys.findLast(k => k.at <= frame) ?? keys[0];
  const right = keys.find(k => k.at >= frame) ?? keys.at(-1);
  const t = left === right ? 0 : (frame-left.at)/(right.at-left.at);
  const u = ease(right.ease,t);
  const mix = (a,b,max,min=0) => Math.max(min,Math.min(max,Math.round(a+(b-a)*u)));
  const arc = right.ease === "arcUp" ? -1 : right.ease === "arcDown" ? 1 : 0;
  const dy = Math.round(arc*height*.12*Math.sin(Math.PI*t));
  const [a,...points] = left.points.map(([x,y],i) => ({
    x:mix(x,right.points[i][0],width), y:mix(y+dy,right.points[i][1]+dy,height)
  }));
  const byte = (color,i) => parseInt(color.slice(i,i+2),16);
  const color = "#" + [1,3,5].map(i => mix(byte(left.color,i),byte(right.color,i),255).toString(16).padStart(2,"0")).join("");
  return { ...mark, a, b:points.at(-1) ?? a, ...(mark.type === "pen" ? {points} : {}),
    size:mix(left.size,right.size,256,1), weight:mix(left.weight,right.weight,16,1), color,
    opacity:right.ease === "fade" && mark.type !== "redact" ? Math.abs(1-2*t) : 1 };
}

export function retime(mark, timing, width, height, stretch=false) {
  const {start,end} = timing;
  if (!mark.keys?.length) return {...mark,start,end};
  if (stretch) {
    const scale = (end-start-1)/Math.max(1,mark.end-mark.start-1);
    const keys = new Map();
    for (const key of mark.keys) {
      const at = start + Math.round((key.at-mark.start)*scale);
      keys.set(at,{...key,at});
    }
    return {...mark,start,end,keys:[...keys.values()]};
  }
  const shift = end-start === mark.end-mark.start ? start-mark.start : 0;
  const keys = mark.keys.map(k => ({...k,at:k.at+shift})).filter(k => k.at >= start && k.at < end);
  for (const at of [start,end-1]) {
    if (at <= mark.start+shift || at >= mark.end-1+shift || keys.some(k => k.at === at)) continue;
    const sample = pose(mark,at-shift,width,height);
    keys.push({ ...geometry(sample), at, ease:"linear" });
  }
  return {...mark,start,end,keys:keys.sort((a,b)=>a.at-b.at)};
}
