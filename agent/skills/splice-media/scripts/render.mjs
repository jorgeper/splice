// Run on a Splice checkout. FFmpeg receives an argument vector, never a shell command.
import { parseArgs } from "node:util";
import { readFileSync, writeFileSync, mkdtempSync, unlinkSync, rmdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";

const option = {type:"string"};
const {positionals:[manifest,track],values} = parseArgs({
  allowPositionals:true, options:{filter:option,input:option,birds:option,from:option,to:option}
});
const files = {screen:"screen.mp4",camera:"camera.mp4",audio:"audio.m4a",system:"system.m4a"};
if (!manifest || !Object.hasOwn(files,track)) throw Error("Expected media.json and a track name.");
const dir = dirname(resolve(manifest));
const {tracks,frames,fps,width,height} = JSON.parse(readFileSync(manifest,"utf8"));
if (!tracks[track]) throw Error("Track missing from checkout.");
const video = track==="screen" || track==="camera";
const duration = frames/fps;
const input = values.input ? resolve(values.input) : tracks[track].input && join(dir,files[track]);
if (!input) throw Error("No recorded input. Supply --input with a local soundtrack.");
const output = join(dir,"out-"+files[track]);
const args = ["-v","error","-xerror","-nostdin","-n","-protocol_whitelist","file","-i",input];
const birds = Number(values.birds ?? 0);
const from = Number(values.from ?? 0), to = Number(values.to ?? duration);
if (!Number.isInteger(birds) || birds<0 || birds>12 || (birds && !video)
    || !(0<=from && from<to && to<=duration)) throw Error("Use 1-12 birds on video and a valid source-time interval.");
const work = birds && mkdtempSync(join(dir,"flock-"));
const sprite = work && join(work,"flight.rgba");
try {
  if (video) {
    const [w,h] = track==="screen" ? [width,height] : [640,360];
    const filters = ["setpts=PTS-STARTPTS",values.filter,"fps="+fps,
      `scale=${w}:${h}:force_original_aspect_ratio=decrease,pad=${w}:${h}:(ow-iw)/2:(oh-ih)/2,setsar=1`,
      "tpad=stop_mode=clone:stop_duration="+duration].filter(Boolean);
    if (birds) {
      writeFileSync(sprite,flight(),{flag:"wx"});
      args.push("-stream_loop","-1","-f","rawvideo","-pix_fmt","rgba","-s","128x128","-r","36","-i",sprite);
      const graph = ["[0:v]"+filters.join(",")+"[base0]"];
      const labels = Array.from({length:birds},(_,i)=>"[bird"+i+"]");
      graph.push("[1:v]split="+birds+labels.join(""));
      for (let i=0;i<birds;i++) {
        const size = Math.max(16,2*Math.round(w*(.023+.006*(i%3))));
        const phase = (i*7)%16;
        const t = `((t-${from})/${to-from})`;
        const x = `(W+w)*(${t}*1.24-${.22*i/birds})-w`;
        const y = `H*(${.12+.04*(i%5)}+.04*sin(5*${t}+${phase})+.014*cos(4*t+${i}))-h/2`;
        graph.push(`[bird${i}]trim=start_frame=${phase},setpts=PTS-STARTPTS,scale=${size}:${size}[wing${i}]`);
        graph.push(`[base${i}][wing${i}]overlay=x='${x}':y='${y}':enable='between(t,${from},${to})'[base${i+1}]`);
      }
      args.push("-filter_complex",graph.join(";"),"-map","[base"+birds+"]");
    } else args.push("-map","0:v:0","-vf",filters.join(","));
    args.push("-an","-frames:v",String(frames),"-c:v","libx264","-crf","16","-pix_fmt","yuv420p");
  } else {
    const samples = frames*(48000/fps);
    const filters = ["asetpts=PTS-STARTPTS",values.filter,"aresample=48000","apad=whole_len="+samples,"atrim=end_sample="+samples].filter(Boolean);
    args.push("-map","0:a:0","-vn","-af",filters.join(","),"-ar","48000","-ac","2","-c:a","aac","-b:a","192k");
  }
  const result = spawnSync("ffmpeg",[...args,"-map_metadata","-1","-movflags","+faststart",output],{stdio:"inherit"});
  if (result.error) throw result.error;
  if (result.status!==0) throw Error("Rendering failed. Check FFmpeg diagnostics and the checkout output.");
  console.log(output);
} finally {
  if (sprite) {
    try { unlinkSync(sprite); } catch (e) { if (e.code!=="ENOENT") throw e; }
    rmdirSync(work);
  }
}

// Original side-view silhouettes. The wrist lags the shoulder on the upstroke.
// Rasterize a short transparent wing cycle once, then composite it at source fps.
function flight() {
  const pixels = Buffer.alloc(16*128*128*4);
  for (let frame=0;frame<16;frame++) {
    function polygon(points,color) {
      for (let y=0;y<128;y++) {
        const cuts = [];
        for (let i=0;i<points.length;i++) {
          const [ax,ay]=points[i], [bx,by]=points[(i+1)%points.length];
          if ((ay<=y)!==(by<=y)) cuts.push(ax+(bx-ax)*(y-ay)/(by-ay));
        }
        cuts.sort((a,b)=>a-b);
        for (let i=0;i<cuts.length;i+=2) for (let x=Math.ceil(cuts[i]);x<cuts[i+1];x++) {
          pixels.writeUInt32BE(color,4*((frame*128+y)*128+x));
        }
      }
    }
    const a = frame*Math.PI/8;
    const y = 64-3*Math.sin(a);
    function wing(sign,color) {
      const elbow = y+20*Math.sin(a);
      const tip = elbow+31*Math.sin(a-.55);
      const wrist = 64+sign*19;
      polygon([[54,y],[wrist-9,elbow],[wrist-29,tip],[wrist-10,tip*.63+elbow*.37],
        [wrist+9,elbow],[78,y]],color);
    }
    wing(1,0x36404aff);
    polygon([[6,y-8],[41,y-3],[62,y-8],[88,y-5],[97,y-11],[106,y-10],[110,y-5],
      [124,y-2],[109,y],[93,y+4],[71,y+9],[42,y+5],[7,y+8],[17,y]],0x18212bff);
    wing(-1,0x222d36ff);
  }
  return pixels;
}
