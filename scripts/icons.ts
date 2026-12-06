// Draw Splice's icon files from icons/icon.svg and icons/icon-small.svg (the one for 32 px and smaller).
// Run it after changing either SVG, and commit what it writes: the build uses the files, not the SVGs.
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const tmp = await mkdtemp(join(tmpdir(), "splice-icons-"));

// The Mac draws an icon's tile 824 px wide in the middle of 1024, so its own icons line up with the others.
async function macSvg(name: string) {
  const svg = await Bun.file(`icons/${name}.svg`).text();
  const inner = svg.match(/<svg\b[^>]*>([\s\S]*)<\/svg>/)?.[1];
  if (!inner) throw Error(`icons/${name}.svg has no drawing`);
  const path = join(tmp, `${name}-mac.svg`);
  await Bun.write(path, `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">` +
    `<g transform="translate(100 100) scale(${824 / 512})">${inner}</g></svg>`);
  return path;
}

// Rasterise one SVG at each size with the same Tauri CLI the release builds with.
async function render(svg: string, sizes: number[]) {
  const out = await mkdtemp(join(tmp, "png-"));
  const cli = Bun.spawnSync(["bunx", "@tauri-apps/cli@2", "icon", svg, "-o", out, "-p", sizes.join(",")]);
  if (cli.exitCode !== 0) throw Error(`Could not draw ${svg}: ${cli.stderr}`);
  const pngs = new Map<number, Uint8Array>();
  for (const size of sizes) pngs.set(size, await Bun.file(join(out, `${size}x${size}.png`)).bytes());
  return pngs;
}

function concat(parts: Uint8Array[]) {
  const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) { all.set(p, at); at += p.length; }
  return all;
}

// A Windows .ico whose entries are PNGs, smallest first.
function ico(entries: [number, Uint8Array][]) {
  const head = new DataView(new ArrayBuffer(6 + 16 * entries.length));
  head.setUint16(2, 1, true);
  head.setUint16(4, entries.length, true);
  let offset = head.byteLength;
  entries.forEach(([size, png], i) => {
    const at = 6 + 16 * i;
    head.setUint8(at, size % 256);
    head.setUint8(at + 1, size % 256);
    head.setUint16(at + 4, 1, true);
    head.setUint16(at + 6, 32, true);
    head.setUint32(at + 8, png.length, true);
    head.setUint32(at + 12, offset, true);
    offset += png.length;
  });
  return concat([new Uint8Array(head.buffer), ...entries.map(([, png]) => png)]);
}

// A Mac .icns whose entries are PNGs, each under its four-letter type.
function icns(entries: [string, Uint8Array][]) {
  const chunks = entries.map(([type, png]) => {
    const head = new DataView(new ArrayBuffer(8));
    for (let i = 0; i < 4; i++) head.setUint8(i, type.charCodeAt(i));
    head.setUint32(4, 8 + png.length);
    return concat([new Uint8Array(head.buffer), png]);
  });
  const head = new DataView(new ArrayBuffer(8));
  for (let i = 0; i < 4; i++) head.setUint8(i, "icns".charCodeAt(i));
  head.setUint32(4, 8 + chunks.reduce((n, c) => n + c.length, 0));
  return concat([new Uint8Array(head.buffer), ...chunks]);
}

try {
  const big = await render("icons/icon.svg", [48, 64, 128, 256]);
  const small = await render("icons/icon-small.svg", [16, 24, 32, 64]);
  const mac = await render(await macSvg("icon"), [64, 128, 256, 512, 1024]);
  const macSmall = await render(await macSvg("icon-small"), [16, 32]);

  await Bun.write("icons/icon.ico", ico([
    [16, small.get(16)!], [24, small.get(24)!], [32, small.get(32)!],
    [48, big.get(48)!], [64, big.get(64)!], [256, big.get(256)!],
  ]));
  await Bun.write("icons/icon.icns", icns([
    ["icp4", macSmall.get(16)!], ["icp5", macSmall.get(32)!], ["ic11", macSmall.get(32)!],
    ["ic12", mac.get(64)!],
    ["ic07", mac.get(128)!], ["ic08", mac.get(256)!], ["ic13", mac.get(256)!],
    ["ic09", mac.get(512)!], ["ic14", mac.get(512)!], ["ic10", mac.get(1024)!],
  ]));
  // The window icon Tauri builds in, and the menu-bar and tray icon.
  await Bun.write("icons/icon.png", big.get(128)!);
  await Bun.write("icons/tray.png", small.get(64)!);
} finally {
  await rm(tmp, { recursive: true, force: true });
}
