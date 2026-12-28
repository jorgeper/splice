import { spawnSync } from "node:child_process";

// Runs an agent client's command line tool. On Windows through PowerShell,
// which finds both a native program and the command an npm install made.
// That command is a script, and Windows comes set to run none: this one
// PowerShell is told to run it, which changes no setting of the machine.
export function runClient(client,args,env=process.env) {
  if (process.platform!=="win32") return spawnSync(client,args,{stdio:"inherit",env});
  return spawnSync("powershell.exe",["-NoProfile","-NonInteractive","-ExecutionPolicy","Bypass","-Command",
    '$cliArgs = ConvertFrom-Json $env:SPLICE_ARGS; & $env:SPLICE_CLIENT @cliArgs; if (!$?) { exit 1 }'],
    {stdio:"inherit",env:{...env,SPLICE_CLIENT:client,SPLICE_ARGS:JSON.stringify(args)}});
}
