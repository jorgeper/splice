// Throwaway, local-only UI preview. No native capture bridge.
import { join, resolve } from "node:path";
import { readdir } from "node:fs/promises";

const files = new Map([
  ["/", "recording-prototype.html"],
  ["/recording-prototype.css", "recording-prototype.css"],
  ["/recording-prototype.js", "recording-prototype.js"],
  ["/tofu/tofu.css", "tofu/tofu.css"],
  ["/app.css", "app.css"],
]);
for (const font of await readdir(resolve("ui", "tofu", "fonts"))) {
  files.set("/tofu/fonts/" + font, join("tofu", "fonts", font));
}

const server = Bun.serve({
  hostname: "127.0.0.1",
  port: 4312,
  fetch(request) {
    const path = files.get(new URL(request.url).pathname);
    return path
      ? new Response(Bun.file(resolve("ui", path)))
      : new Response("Not found", { status: 404 });
  },
});
console.log(`Splice recording mocks: ${server.url}?variant=A`);
