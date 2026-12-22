import { checkCall } from "./agent-tools.js";
import { checkCrop, editMarks } from "./agent-edit.js";
import { geometry } from "./motion.js";

const {invoke,Channel} = window.__TAURI__.core;

function describe(mark) {
  const {id,type,aiOnly,guideNote,start,end,fade,keys,value:text,number,brush,style,ends,shape,smooth} = mark;
  return {id,type,aiOnly:!!aiOnly,guideNote,start,end,fade,keys,text,number,brush,style,ends,shape,smooth,...geometry(mark)};
}

export async function dispatch(adapter,{name,args}) {
  checkCall(name,args);
  const {editor:_,revision,...params} = args;
  const op = name.slice("splice_".length);
  const doc = adapter.state();
  if (doc.fps) {
    doc.rawMedia = !!adapter.rawMedia;
    doc.mediaJob = adapter.mediaJob;
  }
  const {width,height,annotations,...rest} = doc;
  if (op==="list") return {result:{kind:doc.fps?"video":"image",title:adapter.title || document.title,width,height}};
  if (op==="state") return {result:{width,height,...rest,annotations:annotations.map(describe)}};
  if (adapter.busy() || document.activeElement?.id==="guideNote" || document.querySelector("dialog[open]")) throw Error("Editor busy. Finish the active operation first.");
  if (op==="track") {
    if (!doc.fps) throw Error("Requires a video project.");
    const proposal = await adapter.track(params);
    return {result:{revision:doc.revision,...proposal}};
  }
  if (op==="frame") {
    const {at=doc.fps ? Math.min(doc.frame,doc.duration-1) : undefined,overlays="output",maxEdge=1280} = params;
    if (at!==undefined && (!doc.fps || at>=doc.duration)) throw Error("Expected a frame inside the edited video.");
    const canvas = document.createElement("canvas");
    const scale = Math.min(1,maxEdge/Math.max(width,height));
    canvas.width = Math.max(1,Math.round(width*scale));
    canvas.height = Math.max(1,Math.round(height*scale));
    const ctx = canvas.getContext("2d");
    ctx.scale(canvas.width/width,canvas.height/height);
    await adapter.paint(ctx,at,overlays);
    const jpeg = canvas.toDataURL("image/jpeg",.9).split(",")[1];
    if (!jpeg) throw Error("Frame unavailable.");
    return {result:{at,width,height,previewWidth:canvas.width,previewHeight:canvas.height,revision:doc.revision},jpeg};
  }
  if (revision!==doc.revision) throw Error("Editor changed. Read splice_state again.");
  if (op.startsWith("media_")) {
    if (!doc.rawMedia) throw Error("Reconnect via Agent and check Allow source video and audio editing.");
    return {result:await adapter.media(op.slice(6),params,revision)};
  }
  let id;
  if (op==="history") {
    if (!doc[params.action]) throw Error("Nothing to "+params.action);
    await adapter.history(params.action);
  } else if (op==="export") {
    if (doc.fps ? params.format==="png" : params.format!=="png") throw Error("Choose a format for this editor.");
    adapter.export(params.format);
  } else if (op==="crop") {
    checkCrop(params.rect,doc);
    await adapter.crop(params.rect);
  } else if (["add","move","update","delete","reorder","keyframes"].includes(op)) {
    const result = editMarks(annotations,op,params,doc,adapter.nextId());
    id = result.id;
    await adapter.commit(result);
  } else if (doc.fps) {
    await adapter.video(op,params);
  } else throw Error("Requires a video project.");
  const updated = adapter.state();
  return {result:{revision:updated.revision,id,frame:updated.frame,exportStatus:updated.exportStatus}};
}

export function connectAgent(adapter) {
  const button = document.getElementById("agent");
  const dialog = document.getElementById("share");
  const raw = document.getElementById("rawMedia");
  let active;
  button.disabled = false;
  button.onclick = async () => {
    if (!active) {
      if (raw) raw.checked = false;
      return dialog.showModal();
    }
    button.disabled = true;
    try {
      await invoke("agent_unshare");
      active = null;
      adapter.session = null;
      adapter.rawMedia = false;
      adapter.mediaJob = undefined;
      button.textContent = "Agent";
      button.setAttribute("aria-pressed","false");
    } catch (e) { adapter.error(e); }
    finally { button.disabled = false; }
  };
  dialog.onclose = async () => {
    if (dialog.returnValue!=="share") return;
    dialog.returnValue = "";
    button.disabled = true;
    try {
      const channel = new Channel();
      channel.onmessage = async ({id,call}) => {
        if (active!==channel) return;
        let reply;
        try { reply = await dispatch(adapter,call); }
        catch (e) { reply = {error:String(e)}; }
        if (active===channel) await invoke("agent_reply",{id,reply}).catch(adapter.error);
      };
      active = adapter.session = channel;
      adapter.rawMedia = !!raw?.checked;
      adapter.title = await invoke("agent_share",{channel,rawMedia:adapter.rawMedia});
      button.setAttribute("aria-pressed","true");
      button.textContent = adapter.rawMedia ? "Disconnect agent + media" : "Disconnect agent";
    } catch (e) { active = null; adapter.error(e); }
    finally { button.disabled = false; }
  };
}
