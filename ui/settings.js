const { invoke } = window.__TAURI__.core;
const $ = selector => document.querySelector(selector);
const defaultShortcut = "CommandOrControl+Alt+Shift+S";
let state;
let recording = false;

const names = {
  Backquote: "`", Minus: "-", Equal: "=", BracketLeft: "[", BracketRight: "]", Backslash: "\\",
  Semicolon: ";", Quote: "'", Comma: ",", Period: ".", Slash: "/",
  ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→",
  PrintScreen: "Print Screen", PageUp: "Page Up", PageDown: "Page Down"
};
function label(shortcut) {
  const mac = state.mac;
  const modifiers = {
    CommandOrControl: mac ? "⌘" : "Ctrl", Control: mac ? "⌃" : "Ctrl",
    Alt: mac ? "⌥" : "Alt", Shift: mac ? "⇧" : "Shift", Super: mac ? "⌘" : "Win"
  };
  return shortcut.split("+").map(part =>
    modifiers[part] ?? names[part] ?? part.replace(/^(Key|Digit)(?=.$)/, "").replace(/^Numpad/, "Num ")
  ).join(mac ? " " : " + ");
}

function show(problem) {
  $("#problem").textContent = problem ? String(problem) : "";
  $("#problem").hidden = !problem;
}
function render() {
  if (!state) return;
  const { settings } = state;
  const custom = settings.shortcut !== defaultShortcut;
  $("#shortcut").textContent = recording ? "Press the keys…" : label(settings.shortcut);
  $("#shortcut").setAttribute("aria-pressed", String(recording));
  $("#resetShortcut").hidden = !custom || recording;
  $("#shortcutNote").textContent = recording ? "Escape cancels"
    : state.shortcutActive ? "Works from any app"
    : "Unavailable: another app may be using it. Pick another.";
  $("#afterCapture").value = settings.afterCapture;
  $("#autoSave").checked = settings.autoSave;
  $("#folder").textContent = state.folder;
  $("#resetFolder").hidden = settings.saveFolder === null;
  $("#launchAtLogin").checked = state.launchAtLogin;
}
// Every change applies at once. A refused change leaves the last good state on screen.
async function run(command, args) {
  try {
    state = await invoke(command, args);
    show();
  } catch (reason) {
    show(reason);
  }
  render();
}
const write = patch => run("settings_write", { settings: { ...state.settings, ...patch } });

async function record(active) {
  if (recording === active) return;
  recording = active;
  await run("settings_recording", { active });
}
$("#shortcut").onclick = () => record(!recording);
$("#shortcut").onblur = () => record(false);
document.addEventListener("keydown", async event => {
  if (!recording) return;
  event.preventDefault();
  event.stopPropagation();
  if (["Control", "Shift", "Alt", "Meta"].includes(event.key) || event.repeat) return;
  const modifiers = [];
  if (event.ctrlKey) modifiers.push("Control");
  if (event.altKey) modifiers.push("Alt");
  if (event.shiftKey) modifiers.push("Shift");
  if (event.metaKey) modifiers.push("Super");
  if (event.key === "Escape" && !modifiers.length) { await record(false); return; }
  // A bare letter as a global shortcut would swallow ordinary typing in every app.
  const alone = /^F\d+$/.test(event.code) || event.code === "PrintScreen";
  if (!event.code || !(alone || modifiers.some(key => key !== "Shift"))) {
    show("Add " + (state.mac ? "Control, Option or Command" : "Ctrl, Alt or the Windows key") + " to the shortcut.");
    return;
  }
  const shortcut = [...modifiers, event.code].join("+");
  if (shortcut === state.settings.shortcut) { await record(false); return; }
  // Writing claims the new shortcut, or restores the previous one when it is refused.
  recording = false;
  await write({ shortcut });
}, true);

$("#resetShortcut").onclick = () => write({ shortcut: defaultShortcut });
$("#afterCapture").onchange = event => write({ afterCapture: event.target.value });
$("#autoSave").onchange = event => write({ autoSave: event.target.checked });
$("#chooseFolder").onclick = () => run("settings_choose_folder");
$("#resetFolder").onclick = () => write({ saveFolder: null });
$("#showFolder").onclick = () => invoke("settings_show_folder").then(() => show(), show);
$("#launchAtLogin").onchange = event => run("settings_launch_at_login", { enabled: event.target.checked });

run("settings_read");
