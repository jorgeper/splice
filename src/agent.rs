//! One authenticated loopback listener per explicitly shared window. Only
//! connection details live on disk. Edits and preview pixels stay in memory.
use crate::{error, project::media::Workspace};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use tauri::{Manager, State, WebviewWindow, ipc::Channel};
use tempfile::TempPath;

#[derive(Default)]
pub struct Shares(Mutex<HashMap<String, Share>>);

struct Share {
    media: Option<Arc<Workspace>>,
    _endpoint: TempPath,
    addr: SocketAddr,
    stopped: Arc<AtomicBool>,
    replies: mpsc::Sender<(String, Value)>,
}

impl Drop for Share {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // Wake accept(). Dropping replies also wakes any waiting request.
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
    }
}

pub fn disconnect(window: &tauri::Window) {
    if let Ok(mut shares) = window.state::<Shares>().0.lock() {
        shares.remove(window.label());
    }
}

/// Ends every share when Splice quits. Quitting closes no window and frees
/// nothing by itself: the file that names each share would stay, and with it
/// the copies of the recordings that an agent had checked out.
pub fn shutdown(app: &tauri::AppHandle) {
    app.state::<Shares>().end();
}
impl Shares {
    fn end(&self) {
        if let Ok(mut shares) = self.0.lock() {
            shares.clear();
        }
    }
}

#[tauri::command]
pub fn agent_share(
    window: WebviewWindow,
    shares: State<Shares>,
    channel: Channel<Value>,
    raw_media: Option<bool>,
) -> Result<String, String> {
    let label = window.label();
    if !label.starts_with("editor-") && !label.starts_with("project-") {
        return Err("Open a screenshot or video project.".into());
    }
    let title = window.title().map_err(error)?;
    let mut shares = shares.0.lock().map_err(error)?;
    shares.remove(label);
    let folder = window.path().home_dir().map_err(error)?.join(".splice-mcp");
    std::fs::create_dir_all(&folder).map_err(error)?;
    let mut share = listen(&folder, move |value| channel.send(value).is_ok())?;
    if raw_media == Some(true) && label.starts_with("project-") {
        share.media = Some(Arc::default());
    }
    shares.insert(label.to_owned(), share);
    Ok(title)
}

pub fn workspace(window: &WebviewWindow) -> Result<Arc<Workspace>, String> {
    window
        .state::<Shares>()
        .0
        .lock()
        .map_err(error)?
        .get(window.label())
        .and_then(|s| s.media.clone())
        .ok_or_else(|| "Share this video editor with source media enabled.".into())
}

#[tauri::command]
pub fn agent_unshare(window: WebviewWindow, shares: State<Shares>) -> Result<(), String> {
    shares.0.lock().map_err(error)?.remove(window.label());
    Ok(())
}

#[tauri::command]
pub fn agent_reply(
    window: WebviewWindow,
    shares: State<Shares>,
    id: String,
    reply: Value,
) -> Result<(), String> {
    let shares = shares.0.lock().map_err(error)?;
    let share = shares.get(window.label()).ok_or("Disconnected")?;
    share.replies.send((id, reply)).map_err(error)
}

fn listen(
    folder: &std::path::Path,
    dispatch: impl Fn(Value) -> bool + Send + 'static,
) -> Result<Share, String> {
    listen_for(folder, Duration::from_secs(45), dispatch)
}

/// `patience` is how long a call may wait for the editor's answer.
fn listen_for(
    folder: &std::path::Path,
    patience: Duration,
    dispatch: impl Fn(Value) -> bool + Send + 'static,
) -> Result<Share, String> {
    let socket = TcpListener::bind(("127.0.0.1", 0)).map_err(error)?;
    let addr = socket.local_addr().map_err(error)?;
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(error)?;
    let token = URL_SAFE_NO_PAD.encode(bytes);
    let mut file = tempfile::Builder::new()
        .prefix("editor-")
        .suffix(".json")
        .rand_bytes(16)
        .tempfile_in(folder)
        .map_err(error)?;
    let endpoint = json!({"port":addr.port(),"token":token});
    serde_json::to_writer(&mut file, &endpoint).map_err(error)?;
    let stopped = Arc::new(AtomicBool::new(false));
    let (replies, rx) = mpsc::channel();
    let share = Share {
        media: None,
        _endpoint: file.into_temp_path(),
        addr,
        stopped: stopped.clone(),
        replies,
    };
    std::thread::Builder::new()
        .name("splice-agent".into())
        .spawn(move || {
            for (seq, stream) in socket.incoming().enumerate() {
                let Ok(mut stream) = stream else { break };
                if stopped.load(Ordering::Acquire) {
                    break;
                }
                let Some(call) = request(&stream, &token) else {
                    continue;
                };
                let id = format!("{}-{seq}", addr.port());
                if stopped.load(Ordering::Acquire) || !dispatch(json!({"id":id, "call":call})) {
                    break;
                }
                // Serialize calls. A late response must never reach another caller.
                let reply = loop {
                    match rx.recv_timeout(patience) {
                        Ok((key, reply)) if key == id => break Some(reply),
                        Ok(_) => {}
                        // The editor is still shared and may yet make the
                        // edit. A connection closed without a word reads as
                        // "Editor disconnected" on the other side.
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            break Some(
                                json!({"error":"Editor busy. Read state before retrying."}),
                            );
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break None,
                    }
                };
                if let Some(reply) = reply
                    && !stopped.load(Ordering::Acquire)
                {
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.write_all(reply.to_string().as_bytes());
                }
            }
        })
        .map_err(error)?;
    Ok(share)
}

fn request(stream: &TcpStream, token: &str) -> Option<Value> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut line = Vec::new();
    BufReader::new(stream.take(1024 * 1024))
        .read_until(b'\n', &mut line)
        .ok()?;
    if !line.ends_with(b"\n") {
        return None;
    }
    let mut request: Value = serde_json::from_slice(&line).ok()?;
    if request.get("token")?.as_str()? != token {
        return None;
    }
    Some(request.get_mut("call")?.take())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_authenticated_calls_reach_the_editor_and_disconnect_removes_discovery() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = mpsc::channel();
        let share = listen(dir.path(), move |msg| tx.send(msg).is_ok()).unwrap();
        let endpoint: Value =
            serde_json::from_slice(&std::fs::read(&share._endpoint).unwrap()).unwrap();
        let send = |token: Value| {
            let mut client = TcpStream::connect(share.addr).unwrap();
            writeln!(
                client,
                "{}",
                json!({"token":token, "call":{"name":"state"}})
            )
            .unwrap();
            client
        };
        let mut bad = send(json!("invalid"));
        assert_eq!(bad.read(&mut [0]).unwrap(), 0);
        assert!(rx.try_recv().is_err());
        let mut good = send(endpoint["token"].clone());
        let msg = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(msg["call"]["name"], "state");
        share
            .replies
            .send((msg["id"].as_str().unwrap().into(), json!(42)))
            .unwrap();
        assert_eq!(serde_json::from_reader::<_, u32>(&mut good).unwrap(), 42);
        drop(share);
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn a_call_the_editor_does_not_answer_in_time_is_told_it_is_busy() {
        let dir = tempfile::tempdir().unwrap();
        let share = listen_for(dir.path(), Duration::from_millis(200), |_| true).unwrap();
        let endpoint: Value =
            serde_json::from_slice(&std::fs::read(&share._endpoint).unwrap()).unwrap();
        let mut client = TcpStream::connect(share.addr).unwrap();
        writeln!(
            client,
            "{}",
            json!({"token":endpoint["token"], "call":{"name":"state"}})
        )
        .unwrap();
        let mut said = String::new();
        client.read_to_string(&mut said).unwrap();
        let said: Value = serde_json::from_str(&said).expect("an answer, not a closed connection");
        assert!(said["error"].as_str().unwrap().contains("busy"));
    }

    #[test]
    fn quitting_ends_every_share() {
        let dir = tempfile::tempdir().unwrap();
        let shares = Shares::default();
        for label in ["editor-1", "project-1"] {
            let share = listen(dir.path(), |_| true).unwrap();
            shares.0.lock().unwrap().insert(label.into(), share);
        }
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
        shares.end();
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
}
