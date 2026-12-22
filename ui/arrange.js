const { invoke } = window.__TAURI__.core;
document.querySelector("#grip").onmousedown = event => {
  if (event.button === 0) invoke("move_recorder");
};
for (const button of document.querySelectorAll("button")) {
  button.onclick = () => invoke("arrange_action", { action:button.value });
}
document.addEventListener("keydown", event => {
  if (event.key === "Escape") invoke("arrange_action", { action:"cancel" });
});
