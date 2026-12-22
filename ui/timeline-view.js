// The scrollable element is shared by every track, including selection and
// playhead. Render only visible tick labels, even for a multi-hour project.
export function timelineView(duration, clock, seek, frame) {
  const $ = id => document.getElementById(id);
  const port = $("scroll"), timeline = $("timeline"), ruler = $("ruler");
  let zoom = 1;
  function draw() {
    const total = duration();
    if (!total) return;
    const width = timeline.clientWidth;
    const spacing = 90*total/width;
    const base = 10**Math.floor(Math.log10(spacing));
    const step = Math.max(1,Math.ceil([1,2,5,10].find(x=>x*base>=spacing)*base));
    const first = Math.floor(port.scrollLeft*total/width/step);
    ruler.replaceChildren();
    for (let n=first; n*step<total; n++) {
      const x = width*n*step/total;
      if (x > port.scrollLeft+port.clientWidth) break;
      const tick = document.createElement("span");
      tick.style.left = x+"px";
      tick.textContent = clock(n*step);
      ruler.append(tick);
    }
  }
  function scale(factor, mouse) {
    const width = port.clientWidth-16;
    if (width <= 0) return;
    const point = mouse == null ? frame()/duration() : (port.scrollLeft+mouse)/timeline.clientWidth;
    const offset = mouse ?? Math.min(width,Math.max(0,point*timeline.clientWidth-port.scrollLeft));
    zoom = Math.min(Math.max(1,zoom*factor),Math.max(1,Math.min(2000000,duration()*24)/width));
    timeline.style.width = "calc("+zoom*100+"% - "+16*zoom+"px)";
    port.scrollLeft = point*timeline.clientWidth-offset;
    $("fit").textContent = zoom === 1 ? "Fit" : Number(zoom.toFixed(1))+"×";
    $("zoomOut").disabled = zoom === 1;
    draw();
  }
  $("zoomIn").onclick = () => scale(1.5);
  $("zoomOut").onclick = () => scale(1/1.5);
  $("fit").onclick = () => scale(0);
  port.addEventListener("wheel",event => {
    if (event.altKey || event.shiftKey || Math.abs(event.deltaX)>Math.abs(event.deltaY)) return;
    event.preventDefault();
    scale(event.deltaY<0 ? 1.25 : .8,event.clientX-port.getBoundingClientRect().left-8);
  },{passive:false});
  ruler.onclick = event => seek(Math.round((event.clientX-ruler.getBoundingClientRect().left)*duration()/timeline.clientWidth));
  port.onscroll = draw;
  new ResizeObserver(draw).observe(ruler);
  return draw;
}
