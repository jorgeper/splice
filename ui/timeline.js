export const length = clips => clips.reduce((sum, clip) => sum + clip.end - clip.start, 0);

// A cut changes the timeline, never the frame numbers in the source files.
export function locate(clips, frame) {
  let offset = 0;
  for (const [index, clip] of clips.entries()) {
    const end = offset + clip.end - clip.start;
    if (frame < end || index === clips.length - 1) {
      return { index, clip, offset, end, source: clip.start + Math.min(frame, end - 1) - offset };
    }
    offset = end;
  }
}

export function slice(clips, from, to) {
  const result = [];
  let offset = 0;
  for (const clip of clips) {
    const end = offset + clip.end - clip.start;
    if (offset < to && end > from) {
      const start = clip.start + Math.max(0, from - offset);
      result.push({ ...clip, start, end: clip.start + Math.min(to, end) - offset });
    }
    offset = end;
  }
  return result;
}

export function remove(clips, from, to) {
  return [...slice(clips, 0, from), ...slice(clips, to, length(clips))];
}
