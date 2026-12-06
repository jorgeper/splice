// Moves through the first-run walkthrough. settings.js, loaded first, runs
// the controls this page shares with the Settings window: `invoke`, `$`,
// `state`, `label` and `show` are its. This file adds the steps and watches
// what Settings does not show: the Screen Recording permission and a first
// capture.
const sections = [...document.querySelectorAll("[data-step]")];
// Set before Splice restarts for the permission, so it returns to that step.
const resumeKey = "splice.welcome.resume";
let steps = sections;
let current = 0;
// The capture count when Try it opened. A capture after that is the first one.
let capturesBefore = null;

function step() {
  return steps[current].dataset.step;
}

function go(index) {
  current = Math.max(0, Math.min(steps.length - 1, index));
  for (const section of sections) section.hidden = section !== steps[current];
  $("#steps").replaceChildren(...steps.map((section, i) => {
    const item = document.createElement("li");
    item.textContent = section.dataset.step;
    if (i < current) item.className = "done";
    if (i === current) item.setAttribute("aria-current", "step");
    return item;
  }));
  const last = current === steps.length - 1;
  $("#back").hidden = current === 0;
  $("#skip").hidden = last;
  $("#next").textContent = last ? "Finish" : "Continue";
  capturesBefore = null;
  watch();
}

async function watch() {
  let view;
  try {
    view = await invoke("settings_read");
  } catch {
    return;
  }
  if (step() === "Permission") {
    const allowed = view.recordingAllowed;
    $("#recordingDot").className = "t-dot " + (allowed ? "ok" : "warn");
    $("#recordingStatus").textContent = allowed
      ? "Splice can take screenshots."
      : "Splice can't see the screen yet.";
    $("#recordingSteps").hidden = allowed;
  }
  if (step() === "Try it") {
    // label() needs settings.js to have read the settings first.
    if (state) $("#tryShortcut").textContent = label(view.settings.shortcut);
    if (capturesBefore === null) capturesBefore = view.captures;
    const done = view.captures > capturesBefore;
    $("#tryDot").hidden = !done;
    $("#tryResult").textContent = done ? "That's your first capture. You're all set." : "";
  }
}

function finish() {
  localStorage.removeItem(resumeKey);
  invoke("welcome_done").catch(show);
}

$("#next").onclick = () => current === steps.length - 1 ? finish() : go(current + 1);
$("#back").onclick = () => go(current - 1);
$("#skip").onclick = finish;
$("#allowRecording").onclick = () => invoke("welcome_request_recording").catch(show);
$("#openPrivacy").onclick = () => invoke("welcome_open_privacy").catch(show);
$("#restart").onclick = () => {
  localStorage.setItem(resumeKey, "Permission");
  invoke("welcome_restart").catch(show);
};
$("#tryCapture").onclick = () => invoke("welcome_capture").catch(show);

invoke("settings_read").then(view => {
  document.body.classList.add(view.mac ? "mac" : "windows");
  steps = sections.filter(section => view.mac || !section.classList.contains("mac-only"));
  const resume = localStorage.getItem(resumeKey);
  localStorage.removeItem(resumeKey);
  go(Math.max(0, steps.findIndex(section => section.dataset.step === resume)));
  // The permission and a capture both happen outside this window.
  setInterval(watch, 1000);
}, show);
