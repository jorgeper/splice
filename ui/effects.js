import { locate, cameraBox } from "./timeline.js";
import { pose } from "./motion.js";
import { draw } from "./editor.js";

export const effects = {
  fadeIn:"Fade in", fadeOut:"Fade out", dissolve:"Crossfade at cut",
  zoom:"Center zoom", follow:"Follow mouse", mono:"Black & white",
  vivid:"Color boost", hue:"Hue spin", negative:"Invert", blur:"Soft focus", flash:"White flash"
};

function cursorAt(points, source) {
  let lo = 0, hi = points.length;
  while (lo < hi) {
    const mid = (lo+hi) >>> 1;
    if (points[mid][0] <= source) lo = mid+1;
    else hi = mid;
  }
  const a = points[Math.max(0,lo-1)], b = points[Math.min(lo,points.length-1)];
  const t = a === b ? 0 : (source-a[0])/(b[0]-a[0]);
  return [a[1]+t*(b[1]-a[1]),a[2]+t*(b[2]-a[2])];
}

export function composite(ctx, project, edit, at, screen, camera, ink, overlays="output") {
  const {width:w,height:h} = project;
  if (screen.readyState < 2) return;
  ctx.drawImage(screen,0,0,w,h);
  if (project.camera && !locate(edit.clips,at).clip.hidden && camera.readyState >= 2) {
    const box = cameraBox(edit,w,h), c = edit.crop;
    ctx.drawImage(camera,c.left*6.4,c.top*3.6,(c.right-c.left)*6.4,(c.bottom-c.top)*3.6,
      box.x,box.y,box.width,box.height);
  }
  if (ink) {
    if (!ink.hidden) ctx.drawImage(ink,0,0);
  } else if (overlays!=="none") {
    for (const mark of edit.annotations) {
      if ((mark.aiOnly && overlays!=="all") || at < mark.start || at >= mark.end) continue;
      const current = pose(mark,at,w,h);
      const fade = !mark.aiOnly && mark.fade ? Math.min(4,Math.floor((mark.end-mark.start-1)/2)) : 0;
      ctx.globalAlpha = (current.opacity ?? 1)*(fade ? Math.min(1,(at-mark.start)/fade,(mark.end-at)/fade) : 1);
      draw(current,ctx);
    }
    ctx.globalAlpha = 1;
  }
}

// Seek detached copies so an agent can sample motion without moving the playhead.
export async function sampleTracks(project,edit,at,screen,camera) {
  const source = locate(edit.clips,at).source;
  return Promise.all([screen,...(project.camera ? [camera] : [])].map(media =>
    new Promise((resolve,reject) => {
      const copy = document.createElement("video");
      const timer = setTimeout(()=>reject(Error("Timed out decoding frame.")),10000);
      copy.muted = true;
      copy.crossOrigin = "anonymous";
      copy.onseeked = () => { clearTimeout(timer); resolve(copy); };
      copy.onerror = () => { clearTimeout(timer); reject(Error("Could not decode frame.")); };
      copy.onloadedmetadata = () => { copy.currentTime = (source+.25)/project.fps; };
      copy.src = media.src;
    })));
}

// Hold the last retained frame at a cut. A dissolve never borrows deleted
// footage or shifts audio, annotation timing or the length of the project.
export function previewEffects(output, screen, camera, ink, refresh) {
  const buffer = document.createElement("canvas");
  const still = document.createElement("canvas");
  let prior, pending;
  async function freeze(project,edit,at) {
    const token = pending = {edit,at};
    const [video,cam] = await sampleTracks(project,edit,at,screen,camera);
    if (pending !== token) return;
    still.width = project.width;
    still.height = project.height;
    composite(still.getContext("2d"),project,edit,at,video,cam);
    prior = token;
    refresh();
  }
  return function render(project,edit,frame,editing,failed) {
    const active = edit.effects.filter(e => e.start <= frame && frame < e.end)
      .sort((a,b)=>Number(b.kind==="dissolve")-Number(a.kind==="dissolve"));
    output.hidden = editing || !active.length;
    if (output.hidden) return;
    const crop = edit.frameCrop ?? {x:0,y:0,width:project.width,height:project.height};
    const {width:w,height:h} = crop;
    if (output.width !== w || output.height !== h || buffer.width !== w || buffer.height !== h) {
      output.width = buffer.width = w;
      output.height = buffer.height = h;
    }
    const ctx = output.getContext("2d");
    ctx.fillStyle = "black";
    ctx.fillRect(0,0,w,h);
    ctx.save();
    ctx.translate(-crop.x,-crop.y);
    composite(ctx,project,edit,frame,screen,camera,ink);
    ctx.restore();
    for (const {kind,start,end,amount} of active) {
      const t = (frame-start)/Math.max(1,end-start-1), strength = amount/100;
      ctx.save();
      if (kind === "dissolve") {
        const at = start-1;
        if (pending?.edit !== edit || pending.at !== at) freeze(project,edit,at).catch(failed);
        if (prior?.edit === edit && prior.at === at) {
          ctx.globalAlpha = strength*(1-t);
          ctx.drawImage(still,-crop.x,-crop.y);
        }
      } else if (["fadeIn","fadeOut","flash"].includes(kind)) {
        ctx.fillStyle = kind === "flash" ? "white" : "black";
        ctx.globalAlpha = strength*(kind === "fadeIn" ? 1-t : kind === "fadeOut" ? t : Math.sin(Math.PI*t));
        ctx.fillRect(0,0,w,h);
      } else {
        buffer.getContext("2d").drawImage(output,0,0);
        if (kind === "zoom" || kind === "follow") {
          const cw = Math.max(2,Math.floor(w/strength/2)*2), ch = Math.max(2,Math.floor(h/strength/2)*2);
          const [x,y] = kind === "follow" ? cursorAt(project.cursor,locate(edit.clips,frame).source)
            : [crop.x+w/2,crop.y+h/2];
          const left = Math.max(0,Math.min(w-cw,x-crop.x-cw/2));
          const top = Math.max(0,Math.min(h-ch,y-crop.y-ch/2));
          ctx.drawImage(buffer,left,top,cw,ch,0,0,w,h);
        } else {
          ctx.filter = {mono:"grayscale("+strength+")", vivid:"saturate("+(1+2*strength)+")",
            negative:"invert("+strength+")", blur:"blur("+(strength*8)+"px)",
            hue:"hue-rotate("+(360*t*strength)+"deg)"}[kind];
          ctx.drawImage(buffer,0,0);
        }
      }
      ctx.restore();
    }
  };
}
