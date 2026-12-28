//! A one-upload desktop OAuth session. Tokens never enter the webview or project.
use super::{Projects, error, path};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{Url, blocking::Client, header::LOCATION};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, Instant, SystemTime},
};
use tauri::{Manager, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

const INSERT: &str = "https://www.googleapis.com/upload/youtube/v3/videos?uploadType=resumable&part=snippet,status&notifySubscribers=false";

#[derive(Clone, Serialize)]
pub struct Prepared {
    file: PathBuf,
    bytes: u64,
    #[serde(skip)]
    modified: SystemTime,
}

impl Prepared {
    pub(super) fn new(file: PathBuf) -> Result<Self, String> {
        let meta = file.metadata().map_err(error)?;
        Ok(Self {
            file,
            bytes: meta.len(),
            modified: meta.modified().map_err(error)?,
        })
    }

    pub(super) fn remember(window: &WebviewWindow, file: PathBuf) -> Result<Self, String> {
        let meta = file.symlink_metadata().map_err(error)?;
        if !meta.is_file()
            || !file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
        {
            return Err("Choose a regular MP4 export.".into());
        }
        let item = Self::new(file)?;
        window
            .state::<Projects>()
            .uploads
            .lock()
            .map_err(error)?
            .insert(window.label().to_owned(), item.clone());
        Ok(item)
    }

    fn open(&self) -> Result<File, String> {
        let file = File::open(&self.file).map_err(error)?;
        let meta = file.metadata().map_err(error)?;
        if self.bytes != meta.len() || self.modified != meta.modified().map_err(error)? {
            return Err("This export changed. Choose it again before uploading.".into());
        }
        Ok(file)
    }
}

#[tauri::command]
pub async fn youtube_choose(window: WebviewWindow) -> Result<Option<Prepared>, String> {
    let project = path(&window)?;
    let Some(chosen) = window
        .dialog()
        .file()
        .set_directory(crate::settings::folder(window.app_handle()))
        .add_filter("Exported MP4", &["mp4"])
        .blocking_pick_file()
    else {
        return Ok(None);
    };
    let file = chosen
        .into_path()
        .map_err(error)?
        .canonicalize()
        .map_err(error)?;
    if [super::SCREEN, super::CAMERA]
        .iter()
        .any(|name| project.with_file_name(name) == file)
    {
        return Err(
            "Choose an edited export. Source tracks can include hidden or cut material.".into(),
        );
    }
    Prepared::remember(&window, file).map(Some)
}

#[derive(Deserialize)]
pub struct Details {
    title: String,
    description: String,
    privacy: String,
    kids: bool,
}

impl Details {
    fn metadata(&self) -> Result<serde_json::Value, String> {
        if self.title.trim().is_empty()
            || self.title.chars().count() > 100
            || self.description.len() > 5000
            || self.title.contains(['<', '>'])
            || self.description.contains(['<', '>'])
            || !matches!(self.privacy.as_str(), "private" | "unlisted" | "public")
        {
            return Err("Check visibility, title (1–100 characters) and description (up to 5,000 bytes). Remove < and >.".into());
        }
        Ok(serde_json::json!({
            "snippet":{"title":self.title.trim(),"description":self.description},
            "status":{"privacyStatus":self.privacy,"selfDeclaredMadeForKids":self.kids}
        }))
    }
}

fn random() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(error)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn callback(line: &str, state: &str) -> Option<Result<String, String>> {
    let target = line.strip_prefix("GET ")?.split_whitespace().next()?;
    if !target.starts_with("/?") {
        return None;
    }
    let url = Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    let query: HashMap<_, _> = url.query_pairs().collect();
    if query.get("state")? != state {
        return None;
    }
    Some(
        query
            .get("code")
            .filter(|code| !code.is_empty())
            .map(|v| v.to_string())
            .ok_or_else(|| "YouTube authorization canceled or denied.".into()),
    )
}

fn wait_for_google(
    listener: TcpListener,
    state: &str,
    closed: impl Fn() -> bool,
) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(error)?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(180) && !closed() {
        let mut stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(error(e)),
        };
        // A connection taken from a listener that does not wait does not wait
        // either: a request that came a moment after it was dropped unread,
        // and the sign-in then ran out of time with the browser long back.
        stream.set_nonblocking(false).map_err(error)?;
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .map_err(error)?;
        let mut line = String::new();
        if BufReader::new((&stream).take(8192))
            .read_line(&mut line)
            .is_err()
        {
            continue;
        }
        let Some(result) = callback(&line, state) else {
            continue;
        };
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nReturn to Splice for the upload status.");
        return result;
    }
    Err("Sign-in timed out or the project closed.".into())
}

fn sign_in(client: &Client, window: &WebviewWindow) -> Result<String, String> {
    let config = window
        .app_handle()
        .path()
        .app_config_dir()
        .map_err(error)?
        .join(".env");
    let values: HashMap<_, _> = dotenvy::from_path_iter(&config)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .collect();
    let value = |key: &str| {
        std::env::var(key).ok()
            .or_else(|| values.get(key).cloned())
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| format!(
                "Set {key} in {} using a Google Desktop app OAuth client. See README for YouTube setup.",
                config.display()
            ))
    };
    let id = value("SPLICE_YOUTUBE_CLIENT_ID")?;
    let secret = value("SPLICE_YOUTUBE_CLIENT_SECRET")?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(error)?;
    let redirect = format!("http://{}/", listener.local_addr().map_err(error)?);
    let state = random()?;
    let verifier = random()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let url = Url::parse_with_params(
        "https://accounts.google.com/o/oauth2/v2/auth",
        [
            ("client_id", id.as_str()),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", "https://www.googleapis.com/auth/youtube.upload"),
            ("prompt", "select_account"),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ],
    )
    .map_err(error)?;
    #[cfg(windows)]
    let mut open = {
        use std::os::windows::process::CommandExt;
        let mut cmd = Command::new("rundll32.exe");
        cmd.creation_flags(0x08000000)
            .arg("url.dll,FileProtocolHandler");
        cmd
    };
    #[cfg(target_os = "macos")]
    let mut open = Command::new("/usr/bin/open");
    if !open.arg(url.as_str()).status().map_err(error)?.success() {
        return Err("Could not open your browser for Google sign-in.".into());
    }
    let code = wait_for_google(listener, &state, || path(window).is_err())?;
    #[derive(Deserialize)]
    struct Grant {
        access_token: String,
    }
    client
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", id.as_str()),
            ("client_secret", &secret),
            ("redirect_uri", &redirect),
            ("code", &code),
            ("code_verifier", &verifier),
            ("grant_type", "authorization_code"),
        ])
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.json::<Grant>())
        .map(|grant| grant.access_token)
        .map_err(|_| "Google sign-in failed. Check the desktop OAuth client and try again.".into())
}

fn upload_url(location: &str) -> Result<Url, String> {
    let url = Url::parse(location).map_err(error)?;
    if url.scheme() != "https"
        || !url
            .host_str()
            .is_some_and(|host| host.ends_with(".googleapis.com"))
    {
        return Err("Unexpected YouTube upload location.".into());
    }
    Ok(url)
}

#[derive(Deserialize, Serialize)]
pub struct Uploaded {
    id: String,
    status: Visibility,
}
#[derive(Deserialize, Serialize)]
struct Visibility {
    #[serde(rename = "privacyStatus")]
    privacy: String,
}

#[tauri::command]
pub async fn youtube_upload(window: WebviewWindow, details: Details) -> Result<Uploaded, String> {
    let metadata = details.metadata()?;
    let prepared = window
        .state::<Projects>()
        .uploads
        .lock()
        .map_err(error)?
        .get(window.label())
        .cloned()
        .ok_or("Choose an exported video first.")?;
    tauri::async_runtime::spawn_blocking(move || {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(error)?;
        let token = sign_in(&client, &window)?;
        path(&window)?;
        transfer(client, token, prepared, metadata)
    })
    .await
    .map_err(error)?
}

fn transfer(
    client: Client,
    token: String,
    prepared: Prepared,
    metadata: serde_json::Value,
) -> Result<Uploaded, String> {
    let file = prepared.open()?;
    let session = client
        .post(INSERT)
        .bearer_auth(&token)
        .header("X-Upload-Content-Type", "video/mp4")
        .header("X-Upload-Content-Length", prepared.bytes)
        .json(&metadata)
        .send()
        .map_err(|_| "Could not reach YouTube.")?;
    if !session.status().is_success() {
        return Err(format!(
            "YouTube rejected the upload ({}). Check API access, quota and channel permissions.",
            session.status()
        ));
    }
    let location = session
        .headers()
        .get(LOCATION)
        .and_then(|h| h.to_str().ok())
        .ok_or("Missing YouTube upload location.")?;
    let response = client
        .put(upload_url(location)?)
        .bearer_auth(&token)
        .timeout(Duration::from_secs(6 * 3600))
        .header("Content-Type", "video/mp4")
        .body(reqwest::blocking::Body::sized(file, prepared.bytes))
        .send()
        .map_err(|_| "Upload interrupted. Check YouTube Studio before retrying.")?;
    if !response.status().is_success() {
        return Err(format!(
            "YouTube returned {}. Check YouTube Studio before retrying.",
            response.status()
        ));
    }
    response
        .json()
        .map_err(|_| "Upload sent. Check YouTube Studio for processing status.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_waits_for_a_request_that_comes_after_its_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let browser = thread::spawn(move || {
            let mut stream = std::net::TcpStream::connect(addr).unwrap();
            thread::sleep(Duration::from_millis(400));
            let _ = stream.write_all(b"GET /?state=current&code=one HTTP/1.1\r\n\r\n");
            let mut reply = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stream, &mut reply);
        });
        let start = Instant::now();
        let code = wait_for_google(listener, "current", || {
            start.elapsed() > Duration::from_secs(3)
        });
        browser.join().unwrap();
        assert_eq!(code.unwrap(), "one");
    }

    #[test]
    fn the_dialog_reads_the_visibility_by_the_name_it_is_sent_under() {
        let sent = serde_json::to_value(Uploaded {
            id: "a".into(),
            status: Visibility {
                privacy: "private".into(),
            },
        })
        .unwrap();
        assert_eq!(sent["status"]["privacyStatus"], "private");
        assert!(include_str!("../../ui/youtube.js").contains("result.status.privacyStatus"));
    }

    #[test]
    fn callback_requires_the_current_session() {
        assert!(callback("GET /?state=other&code=1 HTTP/1.1", "current").is_none());
        assert!(
            callback("GET /?state=current&error=denied HTTP/1.1", "current")
                .unwrap()
                .is_err()
        );
        assert_eq!(
            callback("GET /?state=current&code=one%2Ftwo HTTP/1.1", "current")
                .unwrap()
                .unwrap(),
            "one/two"
        );
    }

    #[test]
    fn upload_metadata_requires_explicit_visibility_and_audience() {
        let mut details = Details {
            title: " Demo ".into(),
            description: String::new(),
            privacy: "private".into(),
            kids: false,
        };
        let body = details.metadata().unwrap();
        assert_eq!(body["status"]["privacyStatus"], "private");
        assert_eq!(body["status"]["selfDeclaredMadeForKids"], false);
        assert_eq!(body["snippet"]["title"], "Demo");
        details.privacy.clear();
        assert!(details.metadata().is_err());
    }

    #[test]
    fn upload_rejects_modified_export() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let prepared = Prepared::new(file.path().to_path_buf()).unwrap();
        file.write_all(b"changed").unwrap();
        assert!(prepared.open().is_err());
    }

    #[test]
    fn only_send_video_to_google_over_https() {
        assert!(upload_url("https://www.googleapis.com/upload/").is_ok());
        assert!(upload_url("http://www.googleapis.com/upload/").is_err());
        assert!(upload_url("https://www.googleapis.com.example.org/").is_err());
    }
}
