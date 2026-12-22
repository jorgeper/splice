// Track names are stable across the editor, project manifest and MCP schema.
export const recordings = {screen:"screen.mp4",camera:"camera.mp4",audio:"audio.m4a",system:"system.m4a"};

export function activeTracks(project,media={}) {
  return Object.keys(recordings).filter(id=>id==="screen" || project[id] || media[recordings[id]]);
}

// Copies and full-file validation can exceed an MCP request timeout. Keep
// the operation attached to this share and expose progress in splice_state.
export async function mediaOperation(action,params,revision) {
  if (this.mediaJob?.status==="pending") throw Error("Media operation pending. Check splice_state.");
  const previous = this.mediaJob?.checkout;
  if (action==="checkout" && previous) throw Error("Apply or discard the current checkout first.");
  const job = this.mediaJob = {action,status:"pending",checkout:previous};
  const session = this.session;
  const perform = async () => {
    try {
      let next;
      if (action==="restore") {
        next = {...this.state().media};
        for (const id of params.tracks) delete next[recordings[id]];
      } else {
        const operation = {action,...params};
        if (action==="checkout") operation.original ??= false;
        const response = await this.process(operation,session);
        if (action==="checkout") Object.assign(job,response);
        else if (action==="apply") next = response.media;
        else delete job.checkout;
      }
      if (next) {
        const check = () => {
          if (session!==this.session || this.busy() || this.state().revision!==revision) {
            throw Error("Editor changed while processing. No tracks switched. Read state again.");
          }
        };
        check();
        if (action==="apply") {
          await this.process({action:"commit",checkout:params.checkout},session);
          delete job.checkout;
          check();
        }
        await this.switchMedia(next);
      }
      job.status = {checkout:"ready",apply:"applied",restore:"restored",discard:"discarded"}[action];
    } catch (e) {
      job.status = "failed";
      job.error = String(e);
    }
    job.revision = this.state().revision;
  };
  let timer;
  await Promise.race([perform(),new Promise(resolve=>{timer=setTimeout(resolve,4000);})]);
  clearTimeout(timer);
  if (job.error) throw Error(job.error);
  return {...job};
}
