import { expect, test } from "bun:test";
import { checkCall, tools } from "../ui/agent-tools.js";
import { checkCrop, editMarks, editVideo, inFrame } from "../ui/agent-edit.js";
import { tracker } from "../ui/tracking.js";
import { activeTracks, mediaOperation } from "../ui/media.js";
import { pose } from "../ui/motion.js";
import { runClient } from "../agent/client.mjs";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";

const editor = "editor-abcdefghijklmnop.json";
const video = {width:320,height:180,frame:5,fps:20,duration:80};
const box = {type:"box",points:[[10,10],[40,40]],aiOnly:true,guideNote:"Start here"};
const guide = editMarks([],"add",box,video,1).layers[0];
const edit = {clips:[{start:0,end:80}],annotations:[guide],effects:[],sounds:[]};

test("stdio negotiates MCP, exposes editor tools and rejects malformed calls without accessing an editor",async ()=>{
  const messages = [
    {id:1,method:"initialize",params:{protocolVersion:"2025-06-18"}},
    {method:"notifications/initialized"},
    {id:2,method:"tools/list"},
    {id:3,method:"tools/call",params:{name:"splice_delete",arguments:{editor:"../bad"}}},
    {id:4,method:"ping"}
  ];
  const child = Bun.spawn([process.execPath,"agent/server.mjs"],{stdin:"pipe",stdout:"pipe"});
  for (const message of messages) child.stdin.write(JSON.stringify({jsonrpc:"2.0",...message})+"\n");
  child.stdin.end();
  const lines = await new Response(child.stdout).text();
  expect(await child.exited).toBe(0);
  const replies = lines.trim().split("\n").map(line=>JSON.parse(line));
  expect(replies.map(r=>r.id)).toEqual([1,2,3,4]);
  expect(replies[0].result.protocolVersion).toBe("2025-06-18");
  expect(replies[1].result.tools.map(t=>t.name)).toContain("splice_keyframes");
  expect(replies[2].result.isError).toBe(true);
});

test("tool contract rejects stale identifiers, unexpected fields and invalid geometry",()=>{
  const params = {editor,revision:1,...box};
  expect(new Set(tools.map(t=>t.name)).size).toBe(tools.length);
  checkCall("splice_add",params);
  for (const extra of [{editor:"../local.json"},{revision:-1},{id:8},{points:[[1.5,2]]},{color:"blue"}]) {
    expect(()=>checkCall("splice_add",{...params,...extra})).toThrow();
  }
  expect(()=>checkCall("splice_eval",{})).toThrow();
  expect(()=>checkCrop({x:0,y:0,width:319,height:180},video)).toThrow();
  expect(()=>checkCrop({x:10,y:0,width:320,height:180},video)).toThrow();
});

test("guides retain notes when animated, moved, retimed and cut without mutating prior edits",()=>{
  expect(guide).toMatchObject({id:1,start:5,end:65,guideNote:"Start here"});
  const keys = [{at:5},{at:25,points:[[50,10],[80,40]]}];
  const motion = editMarks([guide],"keyframes",{id:1,mode:"replace",keys},video);
  const moved = editMarks(motion.layers,"move",{id:1,dx:10,dy:20},video);
  expect(pose(moved.layers[0],15,320,180).a).toEqual({x:40,y:30});
  expect(guide.a.x).toBe(10);
  expect(motion.layers[0].keys[0].points[0]).toEqual([10,10]);
  const updated = editMarks(moved.layers,"update",{id:1,start:10,end:70},video);
  expect(updated.layers[0].keys[1].at).toBe(30);
  const cut = editVideo({...edit,annotations:updated.layers},"timeline",{action:"keep",start:15,end:60},video);
  expect(cut.annotations[0]).toMatchObject({start:0,end:45,aiOnly:true,guideNote:"Start here"});
  const normal = editMarks(updated.layers,"update",{id:1,aiOnly:false},video);
  expect(normal.layers[0].guideNote).toBe("");
});

test("reject invalid edits before they reach history",()=>{
  for (const patch of [{type:"redact"},{points:[[1,1]]},{start:79,end:82},{type:"text",points:[[10,10]]}]) {
    expect(()=>editMarks([],"add",{...box,...patch},video,1)).toThrow();
  }
  expect(()=>editMarks([guide],"move",{id:1,dx:-11,dy:0},video)).toThrow();
  expect(()=>editMarks([guide],"keyframes",{id:1,mode:"merge",keys:[{at:65}]},video)).toThrow();
  expect(()=>editVideo(edit,"timeline",{action:"delete",start:0,end:80},video)).toThrow();
  expect(()=>editVideo(edit,"webcam",{x:90},video)).toThrow();
});

test("raw media calls accept track IDs and a checkout, never agent-supplied paths",()=>{
  const args={editor,revision:3,tracks:["screen","audio"]};
  checkCall("splice_media_checkout",args);
  expect(()=>checkCall("splice_media_checkout",{...args,tracks:["../private.mp4"]})).toThrow();
  expect(()=>checkCall("splice_media_apply",{editor,revision:3,checkout:"splice-media-abcdefghijklmnop",output:"out.mp4"})).toThrow();
  expect(activeTracks({audio:true},{"system.m4a":"new"})).toEqual(["screen","audio","system"]);
  expect(activeTracks({audio:true},{})).toEqual(["screen","audio"]);
});

test("a concurrent edit stops a media import before switching or committing files",async ()=>{
  let revision=4;
  const calls=[];
  const adapter={
    session:{},busy:()=>false,state:()=>({revision}),
    async process({action}) {
      calls.push(action);
      revision++;
      return {media:{"screen.mp4":"updated"}};
    },
    switchMedia(){ throw Error("Unexpected switch"); }
  };
  await expect(mediaOperation.call(adapter,"apply",{checkout:"id"},4)).rejects.toThrow("Editor changed");
  expect(calls).toEqual(["apply"]);
});

test("a guide follows a textured patch and reports when it is lost",()=>{
  const image = (x,y) => {
    const data = new Uint8Array(80*60*4);
    if (x!==undefined) for (let j=0;j<20;j++) for (let i=0;i<20;i++) {
      const offset = 4*((j+y)*80+i+x);
      data.fill(80+((i*7+j*3)%160),offset,offset+3);
    }
    return {data,width:80,height:60};
  };
  const match = tracker(image(20,20),{x:20,y:20,w:20,h:20});
  expect(match(image(25,17))).toEqual({dx:5,dy:-3});
  expect(match(image(30,22))).toEqual({dx:10,dy:2});
  expect(match(image())).toBeNull();
  expect(()=>tracker(image(),{x:20,y:20,w:20,h:20})).toThrow();
});

test("track settings, clip options and timed effects use the shared edited timeline",()=>{
  const project = {...video,audio:true,camera:true,effects:{zoom:"Zoom"}};
  let next = editVideo(edit,"timeline",{action:"split",at:12},project);
  next = editVideo(next,"clip",{index:1,muted:true},project);
  next = editVideo(next,"audio",{micGain:130},project);
  next = editVideo(next,"webcam",{x:80,size:25},project);
  next = editVideo(next,"cue",{track:"effects",action:"add",kind:"zoom",start:10,end:27,amount:150},project);
  next = editVideo(next,"timeline",{action:"delete",start:8,end:15},project);
  expect(next).toMatchObject({micGain:130,x:80,size:25});
  expect(next.clips[1]).toMatchObject({start:15,muted:true});
  expect(next.effects[0]).toMatchObject({start:8,end:20,amount:150});
  expect(edit.effects).toHaveLength(0);
});

test("an edit with a point outside the frame is known before it is saved",()=>{
  const pen = {type:"pen",a:{x:40,y:2},b:{x:90,y:6},points:[{x:60,y:4},{x:90,y:6}],start:0,end:20};
  expect(inFrame([pen],video)).toBe(true);
  // A stroke with an arrowhead, resized about a corner of its box above the frame.
  const squeezed = {...pen,a:{x:40,y:-3},points:[{x:60,y:-1},{x:90,y:6}]};
  expect(inFrame([pen,squeezed],video)).toBe(false);
  expect(inFrame([{...pen,keys:[{at:5,ease:"linear",points:[[40,2],[60,4],[video.width+1,6]]}]}],video)).toBe(false);
  expect(inFrame([{...pen,b:{x:video.width,y:video.height},points:[{x:video.width,y:video.height}]}],video)).toBe(true);
});

test.skipIf(process.platform!=="win32")("a client installed by npm is run where PowerShell allows no scripts",()=>{
  // As npm installs a command on Windows: a script for PowerShell, which it
  // prefers, and one for cmd. The stand-in writes down what it was given.
  const dir = mkdtempSync(join(tmpdir(),"splice-client-"));
  try {
    writeFileSync(join(dir,"standin.ps1"),'$args -join "|" | Set-Content -Encoding utf8 (Join-Path $PSScriptRoot "got.txt")\n');
    writeFileSync(join(dir,"standin.cmd"),'@echo off\r\necho %*> "%~dp0got.txt"\r\n');
    const args = ["mcp","add","splice","--","C:\\Program Files\\node.exe","a path/server.mjs"];
    // The setting Windows comes with, for this one PowerShell.
    const env = {...process.env,PATH:dir+delimiter+process.env.PATH,PSExecutionPolicyPreference:"Restricted"};
    const result = runClient("standin",args,{...env});
    expect(result.status).toBe(0);
    expect(readFileSync(join(dir,"got.txt"),"utf8").replace(/^\uFEFF/,"").trim()).toBe(args.join("|"));
  } finally {
    rmSync(dir,{recursive:true,force:true});
  }
});
