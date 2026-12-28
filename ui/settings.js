const { invoke } = window.__TAURI__.core;
const $ = selector => document.querySelector(selector);
// Each recordable shortcut: its default and the flag that says the system gave it to Splice.
const shortcuts = {
  shortcut: { fallback: "CommandOrControl+Alt+Shift+S", active: "regionActive" },
  screenShortcut: { fallback: "CommandOrControl+Alt+Shift+F", active: "screenActive" },
  recordShortcut: { fallback: "CommandOrControl+Alt+Shift+R", active: "recordActive" }
};
let state;
// The key of the shortcut being recorded, or null.
let recording = null;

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
  for (const [key, { fallback, active }] of Object.entries(shortcuts)) {
    const button = $(`[data-shortcut="${key}"]`);
    const now = recording === key;
    button.textContent = now ? "Press the keys…" : label(settings[key]);
    button.setAttribute("aria-pressed", String(now));
    $(`[data-reset="${key}"]`).hidden = settings[key] === fallback || now;
    $(`#${key}Note`).textContent = now ? "Escape cancels"
      : recording ? ""
      : state[active] ? "Works from any app"
      : "Unavailable: another app may be using it. Pick another.";
  }
  $("#afterCapture").value = settings.afterCapture;
  $("#autoSave").checked = settings.autoSave;
  // The walkthrough has no such row.
  if ($("#recordPointer")) $("#recordPointer").checked = settings.recordPointer;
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
// The recording bar, the walkthrough or another window may have changed a
// setting since this page read them, and a write carries all of them. So what
// was changed here goes over what Splice holds now, not over what the page
// remembers: that undid the change made elsewhere.
async function write(patch) {
  let { settings } = state;
  try {
    ({ settings } = await invoke("settings_read"));
  } catch { /* The write below says what is wrong. */ }
  return run("settings_write", { settings: { ...settings, ...patch } });
}

// While recording, Splice lets go of its shortcuts so pressing one reaches this window.
async function record(key) {
  if (recording === key) return;
  const was = recording;
  recording = key;
  if (Boolean(was) === Boolean(key)) { render(); return; }
  await run("settings_recording", { active: Boolean(key) });
}
for (const button of document.querySelectorAll("[data-shortcut]")) {
  const key = button.dataset.shortcut;
  button.onclick = () => record(recording === key ? null : key);
  button.onblur = () => { if (recording === key) record(null); };
}
// A click does not give a button the focus in every web view, so it would
// never lose it. Leaving the button any other way ends the wait for keys too.
window.addEventListener("blur", () => record(null));
document.addEventListener("pointerdown", event => {
  if (recording && !event.target.closest("[data-shortcut]")) record(null);
});
for (const button of document.querySelectorAll("[data-reset]")) {
  const key = button.dataset.reset;
  button.onclick = () => write({ [key]: shortcuts[key].fallback });
}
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
  if (event.key === "Escape" && !modifiers.length) { await record(null); return; }
  // A bare letter as a global shortcut would swallow ordinary typing in every app.
  const alone = /^F\d+$/.test(event.code) || event.code === "PrintScreen";
  if (!event.code || !(alone || modifiers.some(key => key !== "Shift"))) {
    show("Add " + (state.mac ? "Control, Option or Command" : "Ctrl, Alt or the Windows key") + " to the shortcut.");
    return;
  }
  const key = recording;
  const shortcut = [...modifiers, event.code].join("+");
  if (shortcut === state.settings[key]) { await record(null); return; }
  // Splice takes its shortcuts back first. Writing then swaps in the new one,
  // or keeps the previous one and shows why when it is refused.
  recording = null;
  await run("settings_recording", { active: false });
  await write({ [key]: shortcut });
}, true);

$("#afterCapture").onchange = event => write({ afterCapture: event.target.value });
$("#autoSave").onchange = event => write({ autoSave: event.target.checked });
if ($("#recordPointer")) $("#recordPointer").onchange = event => write({ recordPointer: event.target.checked });
$("#chooseFolder").onclick = () => run("settings_choose_folder");
$("#resetFolder").onclick = () => write({ saveFolder: null });
$("#showFolder").onclick = () => invoke("settings_show_folder").then(() => show(), show);
$("#launchAtLogin").onchange = event => run("settings_launch_at_login", { enabled: event.target.checked });
// Only the Settings window has this button; the walkthrough shares this script.
const showWelcome = $("#showWelcome");
if (showWelcome) showWelcome.onclick = () => invoke("welcome_open").then(() => show(), show);

run("settings_read");
