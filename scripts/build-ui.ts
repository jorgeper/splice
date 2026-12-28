// Bundle the pinned design system for offline use by both native web views.
import { bundleCss, iconSvg, type IconName } from "tofu/server";
import { copyFile, mkdir } from "node:fs/promises";
import { basename } from "node:path";

const out = "ui/tofu";
await mkdir(out + "/fonts", { recursive: true });
const { css, fonts } = await bundleCss("node_modules/tofu/src/tofu.css", { fontsAt: "./fonts/" });
await Bun.write(out + "/tofu.css", css);
for (const font of fonts) await Bun.write(out + "/" + font.path, font.bytes);

const symbols: string[] = [];
function add(name: string, svg: string) {
  const inner = svg.match(/<svg\b[^>]*>([\s\S]*?)<\/svg>/)?.[1];
  if (!inner) throw Error("Missing icon geometry for " + name);
  symbols.push(`<symbol id="${name}" viewBox="0 0 24 24">${inner}</symbol>`);
}
for (const name of ["delete", "edit", "eye-off", "undo", "palette", "download", "copy"] satisfies IconName[]) {
  add(name, iconSvg(name));
}
for (const name of ["bring-to-front", "send-to-back", "mouse-pointer-2", "square-dashed", "copy-x", "arrow-up-right", "square", "highlighter", "type", "hash", "crop", "redo-2", "circle", "play", "pause", "folder-open"]) {
  add(name, await Bun.file("node_modules/lucide-static/icons/" + name + ".svg").text());
}
await Bun.write(out + "/icons.svg", '<svg xmlns="http://www.w3.org/2000/svg">' + symbols.join("\n") + "</svg>");
await copyFile("node_modules/tofu/LICENSE", out + "/LICENSE-tofu.txt");
await copyFile("node_modules/lucide-static/LICENSE", out + "/LICENSE-lucide.txt");
for await (const file of new Bun.Glob("node_modules/tofu/src/fonts/OFL-*.txt").scan(".")) {
  await copyFile(file, out + "/fonts/" + basename(file));
}

const ink = await Bun.build({ entrypoints: ["scripts/ink.js"], outdir: "ui/vendor", format: "iife", minify: true });
if (!ink.success) throw new AggregateError(ink.logs, "Failed to bundle pen brushes");
await copyFile("node_modules/perfect-freehand/LICENSE", "ui/vendor/LICENSE-perfect-freehand.txt");
