export function playbackOptions(system, devices) {
  system.replaceChildren(new Option("Off", ""));
  for (const [kind, label] of [["output","Playback devices"],["input","Audio inputs and mixes"]]) {
    const group = document.createElement("optgroup");
    group.label = label;
    for (const [id, name] of devices) {
      if (id.startsWith(kind + ":")) group.append(new Option(name, id));
    }
    if (group.childElementCount) system.append(group);
  }
  system.disabled = !devices.length;
}
