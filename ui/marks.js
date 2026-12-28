const tools = [
  ["select", "Select and move", "mouse-pointer-2"], ["area", "Select area to copy", "square-dashed"], ["arrow", "Arrow", "arrow-up-right"],
  ["box", "Rectangle", "square"], ["pen", "Pen", "edit"], ["highlight", "Highlight", "highlighter"],
  ["text", "Text", "type"], ["step", "Number", "hash"], ["redact", "Redact", "eye-off"], ["crop", "Crop", "crop"]
  // A video is not copied, so it has no area to select.
].filter(([tool]) => tool !== "area" || !document.getElementById("ink"));
document.getElementById("markTools").innerHTML = tools.map(([tool, label, icon]) =>
  `<button type="button" class="t-btn icon quiet" data-tool="${tool}" aria-pressed="${tool === "arrow"}" aria-label="${label}" title="${label}${tool === "select" ? " (V)" : ""}"><svg class="tool-icon" aria-hidden="true"><use href="tofu/icons.svg#${icon}"></use></svg></button>`
).join("");
document.getElementById("options").innerHTML = `
  <label title="Color">Color <input id="color" type="color" value="#ed483d"></label>
  <label title="Stroke width">Width <input id="size" type="range" min="1" max="16" step="1" value="4"><output id="weightValue" for="size">4</output></label>
  <label>Shape <select id="shape"><option value="tapered">Tapered</option><option value="block">Block</option><option value="classic">Classic</option></select></label>
  <label>Brush <select id="brush"><option value="ink">Ink</option><option value="calligraphy">Calligraphy</option><option value="fountain">Fountain pen</option><option value="pencil">Pencil</option><option value="fineliner">Fineliner</option></select></label>
  <label class="smooth-option" title="Smooth freehand curves"><input id="smooth" type="checkbox" role="switch"> Smooth</label>
  <label>Line <select id="lineStyle"><option value="solid">Solid</option><option value="dashed">Dashed</option><option value="dotted">Dotted</option></select></label>
  <label>Ends <select id="ends"><option value="tip">Single</option><option value="both">Double</option><option value="none">None</option></select></label>
  <label>Number <input id="numberValue" type="number" min="1" step="1"></label>
  <label class="smooth-option" title="Blue guide for the agent. Excluded from copies and exports."><input id="aiOnly" type="checkbox"> AI only</label>
  <label class="smooth-option">Note <input id="guideNote" type="text" maxlength="500" placeholder="What should the agent do?"></label>
  <div id="layerActions" role="group" aria-label="Layer actions" hidden>
    <button type="button" id="editText" class="t-btn small icon quiet" aria-label="Edit text" title="Edit text"><svg class="tool-icon" aria-hidden="true"><use href="tofu/icons.svg#edit"></use></svg></button>
    <button type="button" id="backward" class="t-btn small icon quiet" aria-label="Send backward" title="Send backward"><svg class="tool-icon" aria-hidden="true"><use href="tofu/icons.svg#send-to-back"></use></svg></button>
    <button type="button" id="forward" class="t-btn small icon quiet" aria-label="Bring forward" title="Bring forward"><svg class="tool-icon" aria-hidden="true"><use href="tofu/icons.svg#bring-to-front"></use></svg></button>
    <button type="button" id="remove" class="t-btn small icon quiet" aria-label="Delete" title="Delete"><svg class="tool-icon" aria-hidden="true"><use href="tofu/icons.svg#delete"></use></svg></button>
  </div>`;

function arrowWings({a,b,size}) {
  const angle = Math.atan2(b.y-a.y,b.x-a.x);
  const head = Math.min(size*5, Math.hypot(b.x-a.x,b.y-a.y)*.65);
  return [-.52,.52].map(offset => ({
    x:b.x-head*Math.cos(angle+offset), y:b.y-head*Math.sin(angle+offset)
  }));
}

function drawCaption(ctx, a, size, value) {
  const height = size * 5;
  ctx.font = `600 ${height}px system-ui`;
  ctx.textBaseline = "top";
  value.split("\n").forEach((line, i) => ctx.fillText(line, a.x, a.y + i * height * 1.2));
}
