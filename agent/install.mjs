// Run from a checkout or extracted GitHub archive. Installed tools keep
// working after that folder moves. Let each CLI own its configuration.
import { copyFileSync, mkdirSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { homedir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const [client,mode] = process.argv.slice(2);
const roots = {codex:".agents",copilot:".copilot",claude:".claude"};
if (!Object.hasOwn(roots,client) || (mode && mode!=="--update")) {
  console.error("Usage: node agent/install.mjs codex|copilot|claude [--update]");
  process.exit(1);
}
const home = homedir();
const root = join(home,".splice-mcp","server");
const entry = join(root,"agent","server.mjs");
const source = fileURLToPath(new URL("../",import.meta.url));
const skills = join(home,roots[client],"skills");
const files = ["splice-edit/SKILL.md","splice-motion/SKILL.md","splice-media/SKILL.md",
  "splice-media/scripts/render.mjs"].map(file=>[
  join(source,"agent","skills",file),join(skills,file)
]);
for (const [src,dest] of files) {
  if (!mode && existsSync(dest) && readFileSync(dest,"utf8")!==readFileSync(src,"utf8")) {
    throw Error("Skill already exists. Review your local copy before --update: "+dest);
  }
}

for (const dir of ["agent","ui"]) mkdirSync(join(root,dir),{recursive:true});
writeFileSync(join(root,"package.json"),'{"type":"module"}\n');
copyFileSync(join(source,"agent","server.mjs"),entry);
copyFileSync(join(source,"ui","agent-tools.js"),join(root,"ui","agent-tools.js"));
if (!mode) {
  const args = ["mcp","add",...(client==="claude"?["--scope","user","--transport","stdio"]:[]),"splice","--",process.execPath,entry];
  // PowerShell resolves both native executables and npm command shims.
  const result = process.platform==="win32"
    ? spawnSync("powershell.exe",["-NoProfile","-NonInteractive","-Command",
      '$cliArgs = ConvertFrom-Json $env:SPLICE_ARGS; & $env:SPLICE_CLIENT @cliArgs; if (!$?) { exit 1 }'],
      {stdio:"inherit",env:{...process.env,SPLICE_CLIENT:client,SPLICE_ARGS:JSON.stringify(args)}})
    : spawnSync(client,args,{stdio:"inherit"});
  if (result.error) throw result.error;
  if (result.status!==0) process.exit(result.status??1);
}
for (const [src,dest] of files) {
  mkdirSync(dirname(dest),{recursive:true});
  copyFileSync(src,dest);
}
console.log("Splice server and skills ready. Restart "+client+" and use Agent in a Splice editor.");
