// Original mono cues. Generate exactly the same samples for audition, playback
// and export, including the noise components. Frequencies are in Hz.
export const sounds = {
  bell:["Bell",1.6], chime:["Doorbell",1.4], shutdown:["Shutdown chime",1.7],
  success:["Success",.9], error:["Error",.55], coin:["Coin",.5], power:["Power up",.8],
  laser:["Laser",.45], pop:["Bubble pop",.2], boing:["Boing",.8], horn:["Air horn",1.1],
  fart:["Fart",.85], whoosh:["Whoosh",.7], snare:["Snare",.32], kick:["Bass drum",.5],
  clap:["Clap",.4], tick:["Clock tick",.13], buzzer:["Buzzer",.65],
  whistle:["Slide whistle",.8], sparkle:["Sparkle",1.2]
};
const rate = 24000;
const cache = new Map();
export function samples(kind) {
  if (cache.has(kind)) return cache.get(kind);
  const duration = sounds[kind][1];
  const data = new Float32Array(Math.round(rate*duration));
  let seed = 15;
  function voice(start, length, frequency, end=frequency, decay=3, wave="sine", gain=.42) {
    let phase = 0, low = 0;
    const first = Math.round(start*rate);
    for (let i=first; i<data.length && i<first+length*rate; i++) {
      const t = (i-first)/rate, u = t/length;
      phase += (frequency+(end-frequency)*u)/rate;
      const sine = Math.sin(2*Math.PI*phase);
      let sample = sine;
      if (wave === "brass") sample = Math.tanh(3*sine+.7*Math.sin(6*Math.PI*phase));
      if (wave === "rasp") sample = Math.tanh(5*Math.sin(6.283*phase+.8*Math.sin(97*t)))*(1+.25*Math.sin(55*t));
      if (wave === "noise") {
        seed = (Math.imul(seed,1664525)+1013904223) >>> 0;
        low += (seed/2147483648-1-low)*frequency;
        sample = low;
      }
      data[i] += sample*gain*Math.exp(-decay*u)*Math.min(1,t*350,(length-t)*80);
    }
  }
  const melody = (notes,step) => notes.forEach((n,i) => voice(i*step,duration-i*step,n,n,5));
  switch (kind) {
    case "bell": voice(0,1.6,880); voice(0,1,2340,2340,5,"sine",.2); break;
    case "chime": melody([659,523],.37); break;
    case "shutdown": melody([784,659,494,392],.21); break;
    case "success": melody([523,659,784,1047],.13); break;
    case "error": melody([330,196],.16); break;
    case "coin": melody([988,1319],.08); break;
    case "power": melody([330,494,659,988,1319],.09); break;
    case "laser": voice(0,.45,1600,90,2,"brass"); break;
    case "pop": voice(0,.2,420,1260,6); break;
    case "boing": voice(0,.15,150,820,0); voice(.15,.65,820,110,3); break;
    case "horn":
      for (const f of [311,392,466]) voice(0,1.1,f,f-9,.8,"brass",.21);
      break;
    case "fart": voice(0,.82,107,38,1,"rasp"); voice(.05,.8,.28,.28,2,"noise",.3); break;
    case "whoosh":
      voice(0,.7,.25,.25,0,"noise",.9);
      data.forEach((s,i) => data[i] = s*Math.sin(Math.PI*i/data.length)**2);
      break;
    case "snare": voice(0,.32,1,1,5,"noise",.75); voice(0,.15,195,135); break;
    case "kick": voice(0,.5,118,29,4,"sine",.9); break;
    case "clap":
      for (const t of [0,.017,.031,.048]) voice(t,.34,.85,.85,16,"noise");
      break;
    case "tick": voice(0,.13,1800,850,10); break;
    case "buzzer": voice(0,.65,125,120,.4,"brass"); break;
    case "whistle": voice(0,.8,520,1700,.4); break;
    case "sparkle": melody([1319,1976,1568,2637,2349,3136],.105); break;
  }
  cache.set(kind,data);
  return data;
}

export function mixer(media) {
  let context;
  const gains = {}, buffers = new Map(), playing = new Map();
  function start() {
    if (!context) {
      context = new AudioContext();
      for (const [key,element] of Object.entries(media)) {
        gains[key] = context.createGain();
        context.createMediaElementSource(element).connect(gains[key]).connect(context.destination);
      }
    }
    if (context.state !== "running") context.resume();
  }
  function volume(key, value) {
    if (context) gains[key].gain.setTargetAtTime(value/100,context.currentTime,.01);
  }
  function play(kind, amount, offset=0, length=Infinity) {
    start();
    if (!buffers.has(kind)) {
      const data = samples(kind);
      const buffer = context.createBuffer(1,data.length,rate);
      buffer.copyToChannel(data,0);
      buffers.set(kind,buffer);
    }
    const source = context.createBufferSource();
    source.buffer = buffers.get(kind);
    const node = context.createGain();
    node.gain.value = amount/100;
    source.connect(node).connect(context.destination);
    source.start(0,offset,Math.min(length,source.buffer.duration));
    return source;
  }
  function sync(items, frame, fps) {
    for (const item of items) {
      if (item.start <= frame && frame < item.end) {
        if (!playing.has(item)) playing.set(item,play(item.kind,item.amount,(frame-item.start)/fps,(item.end-frame)/fps));
      } else if (playing.has(item)) {
        playing.get(item).stop();
        playing.delete(item);
      }
    }
  }
  function stop() {
    for (const source of playing.values()) source.stop();
    playing.clear();
  }
  return {start,volume,play,sync,stop};
}
