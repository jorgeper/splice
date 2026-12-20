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
