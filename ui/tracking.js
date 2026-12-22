// Follow the texture in a guide, without recognizing or identifying people.
// Produce candidate keys only. An agent can inspect and correct the motion
// before adding it to an output mark.
import { pose } from "./motion.js";
import { locate } from "./timeline.js";

export function tracker(image,box) {
  const {width,height} = image;
  const {x,y,w,h} = box;
  if (w<8 || h<8) throw Error("Draw a larger guide around the subject.");
  const offsets = [];
  for (let j=0;j<12;j++) for (let i=0;i<12;i++) {
    offsets.push(4*(Math.floor((j+.5)*h/12)*width+Math.floor((i+.5)*w/12)));
  }
  const patch = (data,x,y) => {
    const start = 4*(y*width+x);
    return offsets.map(offset=>luma(data,start+offset));
  };
  const reference = patch(image.data,x,y);
  const mean = reference.reduce((a,b)=>a+b,0)/reference.length;
  if (reference.reduce((sum,p)=>sum+Math.abs(p-mean),0)<reference.length*8) {
    throw Error("Too little detail to track. Include a distinctive edge or feature.");
  }
  let previous = reference, left=x, top=y;
  return ({data}) => {
    let best = Infinity, bx=left, by=top;
    const radius = Math.min(48,Math.max(12,Math.round(Math.max(w,h)*.65)));
    function search(cx,cy,range,step) {
      for (let j=cy-range;j<=cy+range;j+=step) {
        if (j<0 || j+h>height) continue;
        for (let i=cx-range;i<=cx+range;i+=step) {
          if (i<0 || i+w>width) continue;
          const base = 4*(j*width+i);
          // Prefer nearby matches and retain the original reference to
          // reduce drift from one background patch to another.
          let cost = (Math.abs(i-left)+Math.abs(j-top))*.04*offsets.length;
          for (let k=0;k<offsets.length && cost<best;k++) {
            const value = luma(data,base+offsets[k]);
            cost += .7*Math.abs(value-previous[k])+.3*Math.abs(value-reference[k]);
          }
          if (cost<best) { best=cost; bx=i; by=j; }
        }
      }
    }
    search(left,top,radius-radius%2,2);
    search(bx,by,2,1);
    if (best/offsets.length>32) return null;
    previous = patch(data,bx,by);
    left=bx; top=by;
    return {dx:bx-x,dy:by-y};
  };
}

function luma(data,i) {
  return (data[i]*77+data[i+1]*150+data[i+2]*29)>>8;
}

export async function trackGuide(project,edit,{id,start,end,samples=16},paint) {
  const mark = edit.annotations.find(m=>m.id===id);
  if (!mark?.aiOnly || !["box","highlight"].includes(mark.type)) throw Error("Choose a rectangular AI guide.");
  if (!(start>=mark.start && start<mark.end && end>start+1 && end<=project.duration)) {
    throw Error("Start inside the guide and include at least two frames.");
  }
  const clip = locate(edit.clips,start);
  if (end>clip.end) throw Error("Track one clip at a time.");
  const {width,height} = project;
  const {a,b} = pose(mark,start,width,height);
  const scale = Math.min(1,640/Math.max(width,height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(width*scale);
  canvas.height = Math.round(height*scale);
  const ctx = canvas.getContext("2d",{willReadFrequently:true});
  const sx=canvas.width/width, sy=canvas.height/height;
  ctx.scale(sx,sy);
  const x = Math.round(Math.min(a.x,b.x)*sx), y = Math.round(Math.min(a.y,b.y)*sy);
  const w = Math.round(Math.max(a.x,b.x)*sx)-x, h = Math.round(Math.max(a.y,b.y)*sy)-y;
  const count = Math.min(end-start,samples);
  const keys = [];
  let match;
  for (let i=0;i<count;i++) {
    const at = start+Math.round(i*(end-start-1)/(count-1));
    await paint(ctx,at);
    const pixels = ctx.getImageData(0,0,canvas.width,canvas.height);
    if (!match) match = tracker(pixels,{x,y,w,h});
    const shift = match(pixels);
    if (!shift) return {keys,lostAt:at};
    const points = [a,b].map(p=>[Math.max(0,Math.min(width,p.x+Math.round(shift.dx/sx))),
      Math.max(0,Math.min(height,p.y+Math.round(shift.dy/sy)))]);
    keys.push({at,points,ease:"linear"});
  }
  return {keys};
}
