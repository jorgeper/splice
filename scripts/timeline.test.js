import { expect, test } from "bun:test";
import { length, locate, remove, slice, cutAnnotations, cameraBox, dragCamera, fullCrop, dragTiming, frameTime } from "../ui/timeline.js";

const clips = [
  { start: 10, end: 40, muted: true },
  { start: 80, end: 100, hidden: true }
];

test("a split preserves timing and clip settings at a previous cut", () => {
  const split = remove(clips, 20, 20);
  expect(length(split)).toBe(50);
  expect(split[1]).toEqual({ start: 30, end: 40, muted: true });
  expect(locate(split, 30).source).toBe(80);
  expect(locate(split, 50).source).toBe(99);
});

test("delete and trim across a gap keep the right source frames and track states", () => {
  expect(remove(clips, 15, 35)).toEqual([
    { start: 10, end: 25, muted: true },
    { start: 85, end: 100, hidden: true }
  ]);
  expect(slice(clips, 15, 35)).toEqual([
    { start: 25, end: 40, muted: true },
    { start: 80, end: 85, hidden: true }
  ]);
  expect(remove(clips, 0, 30)).toEqual([clips[1]]);
});

test("annotations follow the remaining frames through splits, ripple deletes and trims", () => {
  const marks = [
    { start: 5, end: 45, tool: "arrow" },
    { start: 16, end: 24, tool: "box" },
    { start: 30, end: 40, tool: "text" }
  ];
  expect(cutAnnotations(marks, 20, 20, false)).toEqual(marks);
  expect(cutAnnotations(marks, 15, 30, false)).toEqual([
    { start: 5, end: 30, tool: "arrow" },
    { start: 15, end: 25, tool: "text" }
  ]);
  expect(cutAnnotations(marks, 15, 30, true)).toEqual([
    { start: 0, end: 15, tool: "arrow" },
    { start: 1, end: 9, tool: "box" }
  ]);
});

test("webcam crop trims the dragged sides without stretching or moving the opposite corner", () => {
  const edit = { size: 50, x: 100, y: 100, crop: fullCrop };
  const cropped = dragCamera(edit, 800, 450, "nw", true, 200, 45);
  expect(cropped.crop).toEqual({ left: 50, top: 20, right: 100, bottom: 100 });
  expect(cameraBox(cropped, 800, 450)).toEqual({ x: 600, y: 270, width: 200, height: 180, full: 400 });
  const resized = dragCamera(cropped, 800, 450, "nw", false, -400, -360);
  expect(cameraBox(resized, 800, 450)).toEqual({ x: 500, y: 180, width: 300, height: 270, full: 600 });
  expect(dragCamera(resized, 800, 450, "e", true, -800, 0).crop.right).toBe(65);
  expect(dragCamera(resized, 800, 450, "", false, -800, 0).x).toBe(0);
});

test("dragging a timed mark preserves duration; dragging its edges leaves at least one frame", () => {
  const mark = { start: 10, end: 30, value: "Label" };
  expect(dragTiming(mark, undefined, 100, 50)).toEqual({ start: 30, end: 50, value: "Label" });
  expect(dragTiming(mark, undefined, -100, 50)).toEqual({ start: 0, end: 20, value: "Label" });
  expect(dragTiming(mark, "start", 50, 50)).toEqual({ ...mark, start: 29 });
  expect(dragTiming(mark, "end", -50, 50)).toEqual({ ...mark, end: 11 });
});

test("a seek to a frame shows that frame, not the one before",()=>{
  // As the web view does it: the time cut to whole millionths of a second,
  // then the last frame that starts at or before it. Frames start at times
  // rounded to a millionth.
  const shown = (seconds,fps)=>{
    const at = Math.trunc(seconds*1e6);
    let n = Math.floor(at*fps/1e6);
    while (Math.round((n+1)*1e6/fps) <= at) n++;
    while (Math.round(n*1e6/fps) > at) n--;
    return n;
  };
  // The start of the frame is not enough: frame 2 at 30 fps starts at 66667.
  expect(shown(2/30,30)).toBe(1);
  expect(shown(1/60,60)).toBe(0);
  for (const fps of [20,30,60]) {
    for (let n = 0; n < 300000; n++) {
      if (shown(frameTime(n,fps),fps) !== n) throw Error(`frame ${n} at ${fps} fps`);
    }
  }
});
