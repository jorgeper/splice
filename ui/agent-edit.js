import { geometry, pose, retime } from "./motion.js";
import { cutAnnotations, length, remove, slice } from "./timeline.js";

function ensure(ok,message) {
  if (!ok) throw Error(message);
}
function vertices(mark,points) {
  const [a,...tail] = points.map(([x,y])=>({x,y}));
  return {...mark,a,b:tail.at(-1) ?? a,...(mark.type==="pen" ? {points:tail} : {})};
}
function validateMark(mark,doc) {
  const {type,keys=[],start,end,fade,aiOnly} = mark;
  const points = geometry(mark).points;
  ensure(type!=="step" || Number.isSafeInteger(mark.number),"Step number out of range.");
  ensure(type!=="text" || mark.value?.trim(),"Text required.");
  ensure(type!=="redact" || !(fade || aiOnly || keys.some(k=>k.ease==="fade")),"Redactions must remain opaque and exported.");
  if (doc.fps) ensure(start<end && end<=doc.duration && keys.length<=128,"Check timing and key count.");
  for (const k of [{points},...keys]) {
    ensure(k.points.length===points.length && k.points.every(([x,y])=>x>=0 && y>=0 && x<=doc.width && y<=doc.height),"Points must match and fit the source.");
    if (k.at!==undefined) ensure(k.at>=start && k.at<end,"Key outside annotation.");
  }
}

// Whether every point of every annotation, in each of its keyframes, lies in
// the frame. The project file cannot hold a point outside it: saving such an
// edit is refused, and with it every save that follows.
export function inFrame(marks,{width,height}) {
  return marks.every(mark=>[geometry(mark),...(mark.keys ?? [])].every(k=>
    k.points.every(([x,y])=>x>=0 && y>=0 && x<=width && y<=height)));
}

function animate(mark,{mode,keys},doc) {
  const timeline = new Map(mode==="replace" ? [] : (mark.keys ?? []).map(k=>[k.at,k]));
  for (const key of keys) {
    if (mode==="remove") {
      ensure(timeline.delete(key.at),"Missing keyframe.");
    } else {
      const sample = pose(mark,key.at,doc.width,doc.height);
      timeline.set(key.at,{...geometry(sample),ease:timeline.get(key.at)?.ease ?? "linear",...key});
    }
  }
  return {...mark,keys:[...timeline.values()].sort((a,b)=>a.at-b.at)};
}

// The document holds source dimensions and the current edited timing. Return
// immutable layers so one tool call is one native undo operation.
export function editMarks(marks,name,args,doc,nextId) {
  const {id,points,text,start,end,...properties} = args;
  const layers = marks.slice();
  const index = layers.findIndex(m=>m.id===id);
  let mark = layers[index];
  if (name!=="add") ensure(mark && mark.type!=="crop","Unknown annotation. Read state again.");
  if (name==="delete") {
    layers.splice(index,1);
    return {layers};
  }
  if (name==="reorder") {
    ensure(args.index<layers.length,"Layer index out of range.");
    layers.splice(index,1);
    layers.splice(args.index,0,mark);
    return {layers,id};
  }
  if (name==="move") {
    const shift = pairs => pairs.map(([x,y])=>[x+args.dx,y+args.dy]);
    mark = vertices(mark,shift(geometry(mark).points));
    if (mark.keys) mark.keys = mark.keys.map(k=>({...k,points:shift(k.points)}));
  } else if (name==="keyframes") {
    ensure(doc.fps,"Only video annotations support motion.");
    mark = animate(mark,args,doc);
  } else {
    ensure(doc.fps || (start===undefined && end===undefined && args.fade===undefined),"Timing requires video.");
    if (name==="add") {
      ensure(!doc.fps || marks.length<32,"Video supports up to 32 annotations.");
      const {type} = args;
      mark = {id:nextId,type,color:"#ed483d",size:4,weight:4,shape:"tapered",smooth:true,
        brush:type==="pen"?"ink":"fineliner",style:"solid",ends:type==="arrow"?"tip":"none",aiOnly:false};
      if (type==="step") mark.number = marks.reduce((n,m)=>Math.max(n,m.number??0),0)+1;
      if (doc.fps) {
        const from = start ?? doc.selection?.[0] ?? Math.min(doc.frame,doc.duration-1);
        const until = start===undefined ? doc.selection?.[1] : undefined;
        Object.assign(mark,{start:from,end:end ?? until ?? Math.min(doc.duration,from+3*doc.fps),fade:false});
      }
    } else {
      ensure(name==="update","Unsupported mark operation.");
      ensure(!mark.keys?.length || !(points || args.size || args.weight || args.color),"Edit animated geometry with keyframes.");
      if (start!==undefined || end!==undefined) {
        mark = retime(mark,{start:start??mark.start,end:end??mark.end},doc.width,doc.height,true);
      }
    }
    if (points) {
      ensure(mark.type==="pen" || points.length===(["text","step"].includes(mark.type)?1:2),"Wrong number of points.");
      mark = vertices(mark,points);
    }
    ensure(text===undefined || mark.type==="text","Only text annotations have text.");
    ensure(args.number===undefined || mark.type==="step","Only step markers have numbers.");
    if (args.aiOnly===false) properties.guideNote = "";
    ensure(!args.guideNote || (args.aiOnly ?? mark.aiOnly),"Notes require AI only.");
    if (args.weight && !args.size) properties.size = Math.max(1,Math.min(256,Math.round(mark.size*args.weight/mark.weight)));
    mark = {...mark,...properties,...(text===undefined?{}:{value:text})};
  }
  validateMark(mark,doc);
  layers[index<0 ? layers.length : index] = mark;
  return {layers,id:mark.id,at:mark.start};
}

export function checkCrop(rect,{width,height,fps}) {
  if (!rect) return;
  ensure(rect.x+rect.width<=width && rect.y+rect.height<=height,"Crop exceeds source.");
  ensure(!fps || Object.values(rect).every(n=>n%2===0),"Use even video crop coordinates and dimensions.");
}

export function checkRange({start,end},total) {
  ensure(start<end && end<=total,"Expected start < end <= duration.");
}

export function editVideo(edit,name,args,project) {
  const {start,end,index,action,track,kind,amount,at} = args;
  const total = length(edit.clips);
  const {width,height} = project;
  switch (name) {
    case "timeline": {
      if (action==="split") {
        ensure(at>0 && at<total,"Split inside a clip.");
        const clips = remove(edit.clips,at,at);
        ensure(clips.length>edit.clips.length,"Already split.");
        return {...edit,clips};
      }
      checkRange(args,total);
      const keep = action==="keep";
      ensure(keep || end-start<total,"Cannot remove all frames.");
      const trim = items => cutAnnotations(items,start,end,keep,width,height);
      return {...edit,clips:(keep?slice:remove)(edit.clips,start,end),
        annotations:trim(edit.annotations), sounds:trim(edit.sounds),
        effects:trim(edit.effects).filter(e=>e.kind!=="dissolve" || e.start>0)};
    }
    case "clip": {
      const {index,...options} = args;
      ensure(edit.clips[index],"No such clip.");
      ensure(options.hidden===undefined || project.camera,"No webcam.");
      ensure(options.muted===undefined || project.audio,"No microphone.");
      ensure(options.systemMuted===undefined || project.system,"No computer audio.");
      return {...edit,clips:edit.clips.map((c,i)=>i===index?{...c,...options}:c)};
    }
    case "audio":
      ensure((project.audio || args.micGain===undefined) && (project.system || args.systemGain===undefined),"Audio track unavailable.");
      return {...edit,...args};
    case "webcam": {
      ensure(project.camera,"No webcam.");
      const c = args.crop;
      ensure(!c || (c.right-c.left>=15 && c.bottom-c.top>=15),"Retain at least 15% of camera.");
      return {...edit,...args};
    }
    case "cue": {
      const items = edit[track].slice();
      if (action!=="add") ensure(items[index],"No such cue.");
      if (action==="delete") items.splice(index,1);
      else {
        checkRange(args,total);
        const sound = track==="sounds";
        ensure(Object.hasOwn(sound?project.sounds:project.effects,kind),"Invalid kind for this track.");
        const zoom = kind==="zoom" || kind==="follow";
        ensure(zoom ? amount>=110 && amount<=400 : amount<=(sound?200:100),"Invalid amount.");
        ensure(kind!=="follow" || project.cursor.length,"No pointer recording.");
        items[action==="add" ? items.length : index] = {start,end,kind,amount};
      }
      return {...edit,[track]:items};
    }
    default: throw Error("Unsupported video edit.");
  }
}
