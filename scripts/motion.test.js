import { expect, test } from "bun:test";
import { curves, geometry, keyAt, pose, retime } from "../ui/motion.js";
import { cutAnnotations } from "../ui/timeline.js";
import { sounds, samples } from "../ui/sounds.js";

const arrow = {
  type:"arrow", a:{x:20,y:50}, b:{x:60,y:60}, start:5, end:30,
  weight:4, size:6, color:"#000000"
};
const target = {...arrow, a:{x:120,y:50}, b:{x:190,y:90}, color:"#ffffff", size:10};
const animated = {...arrow, keys:keyAt({...target,keys:keyAt(arrow,5,"linear")},25,"linear")};
const sample = (mark,at) => pose(mark,at,200,100);

test("every motion curve reaches both poses and holds the last one", () => {
  for (const ease of Object.keys(curves)) {
    const mark = {...animated, keys:keyAt({...target,keys:animated.keys},25,ease)};
    expect(geometry(sample(mark,5))).toEqual(geometry(arrow));
    expect(geometry(sample(mark,25))).toEqual(geometry(target));
    expect(geometry(sample(mark,29))).toEqual(geometry(target));
  }
  expect(sample(animated,15)).toMatchObject({a:{x:70,y:50},b:{x:125,y:75},size:8,color:"#808080"});
});

test("freehand vertices animate together and redaction never becomes transparent", () => {
  const pen = {...arrow,type:"pen",points:[arrow.b,arrow.a]};
  const keys = keyAt({...pen,points:[target.b,target.a],keys:keyAt(pen,5,"linear")},25,"fade");
  expect(sample({...pen,keys},15).points).toEqual([{x:125,y:75},{x:70,y:50}]);
  expect(sample({...pen,keys},15).opacity).toBe(0);
  expect(sample({...animated,type:"redact",keys},15).opacity).toBe(1);
});

test("a later first key anchors the start and timing changes keep keys inside their block", () => {
  expect(keyAt(arrow,20,"bounce").map(k=>k.at)).toEqual([5,20]);
  const moved = retime(animated,{start:15,end:40},200,100);
  expect(sample(moved,25).a.x).toBe(70);
  const trimmed = retime(animated,{start:15,end:30},200,100);
  expect(sample(trimmed,15).a.x).toBe(70);
  const stretched = retime(animated,{start:50,end:99},200,100,true);
  expect(stretched.keys.map(k=>k.at)).toEqual([50,90]);
  const [cut] = cutAnnotations([animated],10,20,false,200,100);
  expect(sample(cut,9).a.x).toBe(sample(animated,9).a.x);
  expect(sample(cut,10).a.x).toBe(sample(animated,20).a.x);
  const [kept] = cutAnnotations([animated],10,20,true,200,100);
  expect(kept.keys.map(k=>k.at)).toEqual([0,9]);
  expect(sample(kept,0).a.x).toBe(45);
});

test("all twenty sounds have a finite, non-silent waveform of the advertised duration", () => {
  expect(Object.keys(sounds)).toHaveLength(20);
  for (const [kind,[,duration]] of Object.entries(sounds)) {
    const data = samples(kind);
    expect(data.length).toBe(Math.round(duration*24000));
    expect(data.every(Number.isFinite)).toBe(true);
    expect(data.some(x=>Math.abs(x)>.1)).toBe(true);
  }
});
