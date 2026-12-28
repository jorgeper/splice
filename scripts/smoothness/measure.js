// Reads a recording of pattern.html and counts what a person would see as
// not smooth: frames that repeat the one before, jumps, and uneven steps.
//
//   bun scripts/smoothness/measure.js <video> [--json]
//   bun scripts/smoothness/measure.js <video> --pointer [--json]
//
// Needs ffmpeg and ffprobe on the PATH.
import { spawnSync } from "node:child_process";

const BITS = 48;

function run(tool, args) {
  const out = spawnSync(tool, args, { maxBuffer: 1 << 30 });
  if (out.status !== 0) throw new Error(`${tool} failed: ${out.stderr}`);
  return out.stdout;
}

export function decode(blocks) {
  const bytes = [0, 0, 0, 0, 0, 0];
  for (let i = 0; i < BITS; i++) if (blocks[i] > 127) bytes[i >> 3] |= 1 << (7 - (i & 7));
  if (((bytes[0] + bytes[1] + bytes[2] + bytes[3] + bytes[4]) & 255) !== bytes[5]) return null;
  return { number: (bytes[0] << 8) | bytes[1], time: (bytes[2] << 8) | bytes[3], late: bytes[4] };
}

// The steps between frames, from what each frame shows and when it is shown.
export function judge(frames, fps) {
  const ideal = 1000 / fps;
  const read = frames.filter(f => f.code);
  const steps = [];
  let doubled = 0, jumps = 0, even = 0, worst = 0;
  const where = [];
  for (let i = 1; i < frames.length; i++) {
    const a = frames[i - 1].code, b = frames[i].code;
    if (!a || !b) continue;
    const step = (b.time - a.time + 65536) % 65536;
    steps.push(step);
    if (b.number === a.number) doubled++;
    else if (step > ideal * 1.5) jumps++;
    if (b.number === a.number || step > ideal * 1.5) where.push(+frames[i].at.toFixed(2));
    if (Math.abs(step - ideal) <= ideal * 0.4) even++;
    worst = Math.max(worst, step);
  }
  // How far each picture is from where a steady recording would put it.
  let time = 0;
  const offsets = read.map((f, i) => {
    if (i) time += (f.code.time - read[i - 1].code.time + 65536) % 65536;
    return time - f.at * 1000;
  });
  const middle = [...offsets].sort((a, b) => a - b)[offsets.length >> 1] ?? 0;
  const off = offsets.map(o => Math.abs(o - middle)).sort((a, b) => a - b);
  const shown = new Set(read.map(f => f.code.number)).size;
  // How fast the pattern itself was drawn: its numbers against its clock.
  const drawn = read.length > 1 ? (read.at(-1).code.number - read[0].code.number + 65536) % 65536 : 0;
  const seconds = frames.length / fps;
  return {
    frames: frames.length,
    unread: frames.length - read.length,
    seconds: +seconds.toFixed(2),
    picturesPerSecond: +(shown / seconds).toFixed(1),
    doubled,
    jumps,
    evenPercent: steps.length ? +(100 * even / steps.length).toFixed(1) : 0,
    worstStepMs: worst,
    // The seconds into the recording at which a frame repeats or jumps.
    unevenAt: where.slice(0, 40),
    idealStepMs: +ideal.toFixed(1),
    offTimeMs: { typical: +(off[off.length >> 1] ?? 0).toFixed(1), p95: +(off[Math.floor(off.length * 0.95)] ?? 0).toFixed(1), worst: +(off.at(-1) ?? 0).toFixed(1) },
    patternPerSecond: time ? +(drawn * 1000 / time).toFixed(1) : 0,
    patternLate: read.length ? read.at(-1).code.late - read[0].code.late : 0,
  };
}

export function measure(video) {
  const info = JSON.parse(run("ffprobe", ["-v", "error", "-select_streams", "v:0", "-show_entries",
    "stream=width,height,r_frame_rate", "-of", "json", video])).streams[0];
  const [num, den] = info.r_frame_rate.split("/").map(Number);
  const fps = num / den;
  const { width, height } = info;
  // Find the magenta bar in a frame from the middle of the first second.
  const first = run("ffmpeg", ["-v", "error", "-ss", "0.5", "-i", video, "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
  let x0 = width, x1 = -1, y0 = height, y1 = -1;
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const i = (y * width + x) * 3;
      if (first[i] > 190 && first[i + 1] < 70 && first[i + 2] > 190) {
        if (x < x0) x0 = x;
        if (x > x1) x1 = x;
        if (y < y0) y0 = y;
        if (y > y1) y1 = y;
      }
    }
  }
  if (x1 < 0) throw new Error("The pattern's magenta bar is not in the recording.");
  const bar = y1 - y0 + 1, wide = x1 - x0 + 1;
  // The middle half of the row of blocks under the bar, one sample per block.
  const crop = `crop=${wide}:${bar}:${x0}:${y1 + 1 + Math.round(bar * 0.75)},scale=${BITS}:1:flags=area,format=gray`;
  const pixels = run("ffmpeg", ["-v", "error", "-i", video, "-vf", crop, "-f", "rawvideo", "-"]);
  const times = run("ffprobe", ["-v", "error", "-select_streams", "v:0", "-show_entries", "frame=pts_time", "-of", "csv=p=0", video])
    .toString().trim().split(/\s+/).map(Number);
  const frames = [];
  for (let i = 0; i * BITS < pixels.length; i++) {
    frames.push({ at: times[i] ?? i / fps, code: decode(pixels.subarray(i * BITS, (i + 1) * BITS)) });
  }
  return { fps, width, height, ...judge(frames, fps) };
}

// A recording of a still screen with the test's own pointer on it: a magenta
// square that moves `speed` pixels a second. Where it is says when it was drawn.
export function measurePointer(video, speed = 600) {
  const info = JSON.parse(run("ffprobe", ["-v", "error", "-select_streams", "v:0", "-show_entries",
    "stream=width,height,r_frame_rate", "-of", "json", video])).streams[0];
  const [num, den] = info.r_frame_rate.split("/").map(Number);
  const fps = num / den, { width, height } = info;
  const rows = 4, top = 110;
  const pixels = run("ffmpeg", ["-v", "error", "-i", video, "-vf", `crop=${width}:${rows}:0:${top}`, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
  const size = width * rows * 3, ideal = 1000 / fps;
  let last = null, doubled = 0, jumps = 0, even = 0, steps = 0, worst = 0, unread = 0, moved = 0;
  const frames = Math.floor(pixels.length / size);
  for (let f = 0; f < frames; f++) {
    let sum = 0, count = 0;
    for (let x = 0; x < width; x++) {
      const i = f * size + x * 3;
      if (pixels[i] > 190 && pixels[i + 1] < 70 && pixels[i + 2] > 190) { sum += x; count++; }
    }
    if (!count) { unread++; last = null; continue; }
    const at = sum / count;
    // The square starts over at the left: that step says nothing.
    if (last !== null && at >= last) {
      const step = (at - last) / speed * 1000;
      steps++;
      if (step < 0.5) doubled++; else { moved++; if (step > ideal * 1.5) jumps++; }
      if (Math.abs(step - ideal) <= ideal * 0.4) even++;
      worst = Math.max(worst, step);
    }
    last = at;
  }
  return { fps, width, height, frames, unread, positionsPerSecond: +(moved / (steps / fps)).toFixed(1), doubled, jumps,
    evenPercent: steps ? +(100 * even / steps).toFixed(1) : 0, worstStepMs: +worst.toFixed(1), idealStepMs: +ideal.toFixed(1) };
}

if (import.meta.main && process.argv.includes("--pointer")) {
  const m = measurePointer(process.argv[2]);
  if (process.argv.includes("--json")) console.log(JSON.stringify(m));
  else {
    console.log(`${m.width}x${m.height} at ${m.fps} fps, ${m.frames} frames, the pointer over a still screen`);
    console.log(`  different pointer positions per second: ${m.positionsPerSecond}`);
    console.log(`  frames where the pointer did not move: ${m.doubled}`);
    console.log(`  jumps (a step over ${(m.idealStepMs * 1.5).toFixed(0)} ms): ${m.jumps}, the longest ${m.worstStepMs} ms`);
    console.log(`  steps of the right length: ${m.evenPercent}%; frames without the pointer: ${m.unread}`);
  }
} else if (import.meta.main) {
  const video = process.argv[2];
  if (!video) {
    console.error("usage: bun scripts/smoothness/measure.js <video> [--json]");
    process.exit(2);
  }
  const m = measure(video);
  if (process.argv.includes("--json")) console.log(JSON.stringify(m));
  else {
    console.log(`${m.width}x${m.height} at ${m.fps} fps, ${m.frames} frames in ${m.seconds} s`);
    console.log(`  different pictures per second: ${m.picturesPerSecond}`);
    console.log(`  frames that repeat the one before: ${m.doubled}`);
    console.log(`  jumps (a step over ${(m.idealStepMs * 1.5).toFixed(0)} ms): ${m.jumps}, the longest ${m.worstStepMs} ms`);
    if (m.unevenAt.length) console.log(`    at ${m.unevenAt.join(", ")} s`);
    console.log(`  steps of the right length: ${m.evenPercent}%`);
    console.log(`  shown off its time: typically ${m.offTimeMs.typical} ms, worst ${m.offTimeMs.worst} ms`);
    console.log(`  the pattern: ${m.patternPerSecond} pictures per second, ${m.patternLate} drawn late; frames not read: ${m.unread}`);
  }
}
