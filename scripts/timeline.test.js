import { expect, test } from "bun:test";
import { length, locate, remove, slice } from "../ui/timeline.js";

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
