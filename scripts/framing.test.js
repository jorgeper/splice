import { expect, test } from "bun:test";
import { frameSize, positionFrame, stretchFrame } from "../ui/framing.js";

test("landscape and portrait guides keep exact even dimensions on odd displays", () => {
  expect(frameSize("wide", 1920, 1080)).toEqual({ width:1920, height:1080 });
  expect(frameSize("short", 1920, 1080)).toEqual({ width:594, height:1056 });
  for (const [format, w, h] of [["wide", 16, 9], ["short", 9, 16]]) {
    const size = frameSize(format, 1377, 925);
    expect(size.width * h).toBe(size.height * w);
    expect(size.width % 2 + size.height % 2).toBe(0);
    expect(size.width <= 1377 && size.height <= 925).toBe(true);
  }
});

const display = { width:1920, height:1080 };
test("moving a frame clamps to the display without resizing", () => {
  const size = frameSize("wide", 1280, 720);
  expect(positionFrame(size, -40, 480, display)).toEqual({x:0, y:360, ...size});
});

test("resizing or redrawing in every direction preserves the anchor and ratio", () => {
  const anchor = { x:960, y:540 };
  for (const corner of ["nw","ne","sw","se"]) {
    const west = corner.includes("w"), north = corner.includes("n");
    const end = { x:west ? -10 : 1940, y:north ? -10 : 1100 };
    const box = stretchFrame("short", anchor, end, display, corner);
    expect(stretchFrame("short", anchor, end, display)).toEqual(box);
    expect(box.x + (west ? box.width : 0)).toBe(anchor.x);
    expect(box.y + (north ? box.height : 0)).toBe(anchor.y);
    expect(box.width * 16).toBe(box.height * 9);
    expect(box.y >= 0 && box.y + box.height <= display.height).toBe(true);
  }
  expect(stretchFrame("wide",{x:1,y:1},{x:0,y:0},display)).toBeNull();
});
