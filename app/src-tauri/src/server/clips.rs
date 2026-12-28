//! The shared clipboard and files of the server's users (development/push.md) on a PC: the screen's history,
//! sending, copying and saving. The same commands and answers as Android (HubPlugin.kt, push/Clips.kt).

use super::clipsync::Received;
use super::protocol::{self, api_url, clip_path};
use super::ServerLink;
use futures_util::{Stream, StreamExt};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tauri::image::JsImage;
use tauri::{AppHandle, Manager, State, Webview};
use tauri_plugin_update_restart::{UpdateRestartExt, WorkKind};
use tokio::io::AsyncWriteExt;

/// For the small requests (the history, the users); sending and saving a file has no limit.
pub(super) const SHORT: Duration = Duration::from_secs(30);
const GONE: &str = "サーバーにありません（30 日を過ぎたか、取り消されました）";

impl ServerLink {
    async fn get_json(&self, path: &str) -> Result<Value, String> {
        let server = self.server()?;
        let res = self
            .http()
            .get(api_url(&server, path))
            .timeout(SHORT)
            .send()
            .await
            .map_err(request_error)?;
        read_json(res).await
    }

    pub(super) async fn post_empty(&self, path: &str) -> Result<(), String> {
        let server = self.server()?;
        let res = self
            .http()
            .post(api_url(&server, path))
            .timeout(SHORT)
            .send()
            .await
            .map_err(request_error)?;
        read_json(res).await.map(|_| ())
    }

    pub(super) async fn send_clip(
        &self,
        query: [(&str, String); 5],
        content_type: &str,
        body: reqwest::Body,
        size: u64,
    ) -> Result<Value, String> {
        let server = self.server()?;
        let req = self
            .http()
            .post(api_url(&server, "clips"))
            .query(&query)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .header(reqwest::header::CONTENT_LENGTH, size)
            .body(body);
        read_json(req.send().await.map_err(request_error)?).await
    }

    async fn clip(&self, id: &str) -> Result<Value, String> {
        let path = clip_path(id, false).ok_or("クリップの ID が不正です")?;
        self.get_json(&path).await.map_err(|e| {
            if e.contains("HTTP 404") {
                GONE.into()
            } else {
                e
            }
        })
    }

    /// The text of a text clip (sent along for small ones, read from the server otherwise).
    pub(super) async fn clip_text(&self, clip: &Value) -> Result<String, String> {
        if let Some(t) = clip.get("text").and_then(Value::as_str) {
            return Ok(t.to_owned());
        }
        let id = clip.get("id").and_then(Value::as_str).unwrap_or("");
        self.data(id).await?.text().await.map_err(request_error)
    }

    /// Reads a synced clip (`messages::is_synced`) and puts it on this PC's clipboard; `number`: from
    /// `clipsync::expect`.
    pub(super) async fn receive(
        &self,
        app: &AppHandle,
        clip: &Value,
        number: u64,
    ) -> Result<(), String> {
        let received = if clip["kind"] == "image" {
            let id = clip.get("id").and_then(Value::as_str).unwrap_or("");
            let file = self.data(id).await?.bytes().await.map_err(request_error)?;
            Received::Picture(file.into())
        } else {
            Received::Text(self.clip_text(clip).await?)
        };
        let app = app.clone();
        // A large picture takes a while to decode
        tauri::async_runtime::spawn_blocking(move || {
            super::clipsync::put_received(&app, number, received)
        })
        .await
        .map_err(|e| e.to_string())?
    }

    async fn data(&self, id: &str) -> Result<reqwest::Response, String> {
        let server = self.server()?;
        let path = clip_path(id, true).ok_or("クリップの ID が不正です")?;
        let res = self
            .http()
            .get(api_url(&server, &path))
            .send()
            .await
            .map_err(request_error)?;
        if res.status().is_success() {
            Ok(res)
        } else {
            Err(GONE.into())
        }
    }
}

fn request_error(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "サーバーが応答しません".into()
    } else {
        // Without the address: its query holds the name of a file being sent, which must not reach a log
        format!("サーバーに接続できません（{}）", e.without_url())
    }
}

/// The body as JSON; for an error, the server's message (`{"code":"...","message":"..."}`) when it gave one.
async fn read_json(res: reqwest::Response) -> Result<Value, String> {
    let code = res.status();
    let text = res.text().await.map_err(request_error)?;
    if !code.is_success() {
        let message = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_owned))
            .filter(|m| !m.is_empty());
        return Err(message
            .unwrap_or_else(|| format!("サーバーがエラーを返しました（HTTP {}）", code.as_u16())));
    }
    if text.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| format!("サーバーの応答を解釈できません（{e}）"))
}

/// The history (sent and received), newest first; `before`: older than this clip. Resolves `{ clips, login }`.
#[tauri::command]
pub async fn clips_list(
    link: State<'_, ServerLink>,
    before: Option<String>,
) -> Result<Value, String> {
    let mut path = "clips?limit=50".to_owned();
    if let Some(b) = before.filter(|b| !b.is_empty()) {
        if clip_path(&b, false).is_none() {
            return Err("クリップの ID が不正です".into());
        }
        path.push_str(&format!("&before={b}"));
    }
    let clips = link.get_json(&path).await?;
    Ok(json!({ "clips": clips, "login": link.status().login }))
}

/// The other users of the server (who a clip can go to). Resolves `{ users }`.
#[tauri::command]
pub async fn clips_users(link: State<'_, ServerLink>) -> Result<Value, String> {
    Ok(json!({ "users": link.get_json("users").await? }))
}

/// Resolves `{ clip }`.
#[tauri::command]
pub async fn clip_send_text(
    app: AppHandle,
    link: State<'_, ServerLink>,
    text: String,
    to: Vec<String>,
) -> Result<Value, String> {
    if text.is_empty() {
        return Err("送るテキストがありません".into());
    }
    // An update asks before it ends Pinohub in the middle of this
    let _work = app.update_restart().begin(WorkKind::Send);
    let query = protocol::create_query("text", &to, "", "text/plain", link.device());
    let size = text.len() as u64;
    let clip = link
        .send_clip(query, "text/plain; charset=utf-8", text.into(), size)
        .await?;
    Ok(json!({ "clip": clip }))
}

/// Lets the user pick a file and sends it, streamed: there is no size limit. Resolves `{ cancelled }` or `{ clip }`.
#[tauri::command]
pub async fn clip_send_file(
    app: AppHandle,
    link: State<'_, ServerLink>,
    to: Vec<String>,
) -> Result<Value, String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("送るファイル")
        .pick_file(move |picked| {
            let _ = tx.send(picked);
        });
    let Some(picked) = rx.await.ok().flatten() else {
        return Ok(json!({ "cancelled": true }));
    };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    let _work = app.update_restart().begin(WorkKind::Send);
    let clip = send_path(&link, &path, &to).await?;
    Ok(json!({ "cancelled": false, "clip": clip }))
}

/// Sends files dropped on the window. Resolves `{ clips }`.
#[tauri::command]
pub async fn clip_send_paths(
    app: AppHandle,
    link: State<'_, ServerLink>,
    paths: Vec<String>,
    to: Vec<String>,
) -> Result<Value, String> {
    let _work = app.update_restart().begin(WorkKind::Send);
    let mut made = Vec::new();
    for p in paths {
        made.push(send_path(&link, Path::new(&p), &to).await?);
    }
    Ok(json!({ "clips": made }))
}

async fn send_path(link: &ServerLink, path: &Path, to: &[String]) -> Result<Value, String> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|e| format!("ファイルを開けません（{e}）"))?;
    let meta = file.metadata().await.map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("フォルダは送れません".into());
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let mime = protocol::mime_of(&name);
    let query = protocol::create_query(protocol::kind_of(mime), to, &name, mime, link.device());
    link.send_clip(query, mime, file.into(), meta.len()).await
}

/// Puts a text clip on this PC's clipboard.
#[tauri::command]
pub async fn clip_copy(
    app: AppHandle,
    link: State<'_, ServerLink>,
    id: String,
) -> Result<(), String> {
    let clip = link.clip(&id).await?;
    let text = match clip.get("text").and_then(Value::as_str) {
        Some(t) => t.to_owned(),
        None => link.data(&id).await?.text().await.map_err(request_error)?,
    };
    // Not a new copy: it is not sent again
    super::clipsync::put(&app, text)
}

/// Puts a picture of the history on this PC's clipboard, drawn to pixels by the screen (lib/clipImage.ts).
#[tauri::command]
pub async fn clip_write_image(webview: Webview, image: JsImage) -> Result<(), String> {
    // The pixels stay in the webview's table while they are written (nothing here waits)
    let resources = webview.resources_table();
    let image = image.into_img(&resources).map_err(|e| e.to_string())?;
    super::clipsync::put_image(webview.app_handle(), &image)
}

/// The type of an image clip, for its `data:` address: `image/<name>` and nothing else in it (the
/// sender names it). An SVG is an image here as in Fixplor: it is drawn by an `<img>` (no script runs,
/// nothing is loaded from outside), and the server hands the content out as an attachment.
fn image_mime(clip: &Value) -> Option<&str> {
    if clip.get("kind").and_then(Value::as_str) != Some("image") {
        return None;
    }
    let mime = clip.get("mime").and_then(Value::as_str)?;
    let name = mime.strip_prefix("image/")?;
    let plain = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'));
    plain.then_some(mime)
}

/// An image clip as a `data:` address, for copying it as an image. Resolves `{ url }`; `url` is null for a clip
/// that is not an image.
#[tauri::command]
pub async fn clip_preview(link: State<'_, ServerLink>, id: String) -> Result<Value, String> {
    use base64::Engine;
    let clip = link.clip(&id).await?;
    let Some(mime) = image_mime(&clip) else {
        return Ok(json!({ "url": null }));
    };
    let bytes = link.data(&id).await?.bytes().await.map_err(request_error)?;
    let url = format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    );
    Ok(json!({ "url": url }))
}

/// Saves a clip to Downloads/pinohub-clip (a new name when one is taken). Resolves `{ path }`; the screen offers to
/// show it in the file manager (opener's `revealItemInDir`).
#[tauri::command]
pub async fn clip_save(
    app: AppHandle,
    link: State<'_, ServerLink>,
    id: String,
) -> Result<Value, String> {
    // An update asks before it ends Pinohub in the middle of this, which would leave a partial file
    let _work = app.update_restart().begin(WorkKind::Download);
    let clip = link.clip(&id).await?;
    let name = clip.get("name").and_then(Value::as_str).unwrap_or("");
    let kind = clip.get("kind").and_then(Value::as_str).unwrap_or("");
    let name = safe_name(name, &id, kind == "text");
    // Without the desktop's own setting (XDG user dirs): ~/Downloads
    let dir = dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .ok_or("ダウンロードのフォルダがありません")?
        .join("pinohub-clip");
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("フォルダを作れません（{e}）"))?;
    let res = link.data(&id).await?;
    let (path, file) = create_new(&dir, &name).await?;
    let body = res.bytes_stream().map(|chunk| chunk.map_err(request_error));
    receive(&SAVING, &path, file, body).await?;
    Ok(json!({ "path": path.to_string_lossy() }))
}

/// The files that saves are writing. An update that interrupts them removes them: a part of a file under its name
/// would look whole. None: that has happened, and Pinohub is ending.
struct Saving(Mutex<Option<BTreeSet<PathBuf>>>);

static SAVING: Saving = Saving::new();

impl Saving {
    const fn new() -> Self {
        Self(Mutex::new(Some(BTreeSet::new())))
    }

    fn lock(&self) -> MutexGuard<'_, Option<BTreeSet<PathBuf>>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `path` is being written. False: the saves were interrupted before, and it is removed.
    fn begin(&self, path: &Path) -> bool {
        match self.lock().as_mut() {
            Some(paths) => {
                paths.insert(path.to_owned());
                true
            }
            None => {
                let _ = std::fs::remove_file(path);
                false
            }
        }
    }

    /// `path` is written or given up. False: an interruption has removed it.
    fn end(&self, path: &Path) -> bool {
        self.lock().as_mut().is_some_and(|paths| paths.remove(path))
    }

    fn interrupt(&self) {
        for path in self.lock().take().into_iter().flatten() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Before Pinohub quits or restarts for an update: the files being saved go.
pub fn interrupt_saves() {
    SAVING.interrupt();
}

/// Writes `body` into the new `file` at `path`. When that fails or is interrupted, nothing stays under the name.
async fn receive<B: AsRef<[u8]>>(
    saving: &Saving,
    path: &Path,
    mut file: tokio::fs::File,
    body: impl Stream<Item = Result<B, String>>,
) -> Result<(), String> {
    const INTERRUPTED: &str = "保存できません";
    if !saving.begin(path) {
        return Err(INTERRUPTED.into());
    }
    let written = async {
        let mut body = std::pin::pin!(body);
        while let Some(chunk) = body.next().await {
            file.write_all(chunk?.as_ref())
                .await
                .map_err(|e| e.to_string())?;
        }
        file.flush().await.map_err(|e| e.to_string())
    }
    .await;
    let kept = saving.end(path);
    if let Err(e) = written {
        drop(file);
        let _ = tokio::fs::remove_file(path).await;
        return Err(format!("受け取れませんでした（{e}）"));
    }
    if kept {
        Ok(())
    } else {
        Err(INTERRUPTED.into())
    }
}

/// Deletes a clip from everyone's history (only its sender may).
#[tauri::command]
pub async fn clip_delete(link: State<'_, ServerLink>, id: String) -> Result<(), String> {
    let server = link.server()?;
    let path = clip_path(&id, false).ok_or("クリップの ID が不正です")?;
    let res = link
        .http()
        .delete(api_url(&server, &path))
        .timeout(SHORT)
        .send()
        .await
        .map_err(request_error)?;
    read_json(res).await.map(|_| ())
}

/// A file name that stays in the folder: no separators or control characters, not empty, not too long.
pub fn safe_name(name: &str, id: &str, text: bool) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim();
    let mut out: String = if cleaned.is_empty() {
        if text {
            format!("{id}.txt")
        } else {
            id.to_owned()
        }
    } else {
        cleaned.to_owned()
    };
    if out.len() > 200 {
        let (stem, ext) = split_ext(&out);
        let ext = ext.to_owned();
        let mut stem: String = stem.to_owned();
        while stem.len() + ext.len() > 200 {
            stem.pop();
        }
        out = stem + &ext;
    }
    out
}

/// `a.tar.gz` -> (`a.tar`, `.gz`); `noext` -> (`noext`, ``).
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// `name`, else `name (1)`, `name (2)`, ...: never over a file that is there.
async fn create_new(dir: &Path, name: &str) -> Result<(PathBuf, tokio::fs::File), String> {
    let (stem, ext) = split_ext(name);
    for n in 0..1000 {
        let candidate = if n == 0 {
            name.to_owned()
        } else {
            format!("{stem} ({n}){ext}")
        };
        let path = dir.join(candidate);
        match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .await
        {
            Ok(f) => return Ok((path, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("保存できません（{e}）")),
        }
    }
    Err("保存できません（同じ名前のファイルが多すぎます）".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_clip_has_a_plain_image_type() {
        let c = |kind: &str, mime: &str| json!({ "kind": kind, "mime": mime });
        assert_eq!(image_mime(&c("image", "image/png")), Some("image/png"));
        assert_eq!(
            image_mime(&c("image", "image/svg+xml")),
            Some("image/svg+xml")
        );
        assert_eq!(image_mime(&c("file", "image/png")), None);
        assert_eq!(image_mime(&c("image", "text/html")), None);
        assert_eq!(image_mime(&c("image", "image/")), None);
        // Nothing but the type may be put in the address
        assert_eq!(image_mime(&c("image", "image/png,<b>")), None);
        assert_eq!(image_mime(&c("image", "image/png;base64")), None);
    }

    #[test]
    fn saved_names_stay_in_the_folder() {
        assert_eq!(safe_name("a.pdf", "01J", false), "a.pdf");
        assert_eq!(safe_name("../x/y.txt", "01J", false), "_x_y.txt");
        assert_eq!(safe_name("", "01J", true), "01J.txt");
        assert_eq!(safe_name("  ", "01J", false), "01J");
        assert_eq!(safe_name("..", "01J", false), "01J");
        assert_eq!(safe_name("a\u{0}b", "01J", false), "a_b");
        let long = format!("{}.png", "あ".repeat(100));
        let out = safe_name(&long, "01J", false);
        assert!(out.len() <= 200 && out.ends_with(".png"), "{out}");
    }

    #[test]
    fn an_interrupted_or_failed_save_leaves_no_file() {
        let dir = std::env::temp_dir().join(format!("pinohub-partial-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let saving = Saving::new();
            let chunks = |all: &[&'static str]| {
                futures_util::stream::iter(all.to_vec()).map(Ok::<_, String>)
            };

            let (kept, file) = create_new(&dir, "kept.txt").await.unwrap();
            assert!(receive(&saving, &kept, file, chunks(&["a", "b"]))
                .await
                .is_ok());
            assert_eq!(std::fs::read(&kept).unwrap(), b"ab");

            let (failed, file) = create_new(&dir, "failed.txt").await.unwrap();
            let body = futures_util::stream::iter([Ok("a"), Err("cut".to_owned())]);
            assert!(receive(&saving, &failed, file, body).await.is_err());
            assert!(!failed.exists());

            // Pinohub is updated in the middle of it
            let (cut, file) = create_new(&dir, "cut.txt").await.unwrap();
            let body = chunks(&["a", "b"]).inspect(|chunk| {
                if chunk.as_deref() == Ok("b") {
                    saving.interrupt();
                }
            });
            assert!(receive(&saving, &cut, file, body).await.is_err());
            assert!(!cut.exists());

            // One that begins after that does not stay either
            let (late, file) = create_new(&dir, "late.txt").await.unwrap();
            assert!(receive(&saving, &late, file, chunks(&["a"])).await.is_err());
            assert!(!late.exists());
            // What was saved before stays
            assert!(kept.exists());
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = std::env::temp_dir().join(format!("pinohub-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let (a, _) = create_new(&dir, "a.txt").await.unwrap();
            let (b, _) = create_new(&dir, "a.txt").await.unwrap();
            let (c, _) = create_new(&dir, "noext").await.unwrap();
            let (d, _) = create_new(&dir, "noext").await.unwrap();
            assert_eq!(a.file_name().unwrap(), "a.txt");
            assert_eq!(b.file_name().unwrap(), "a (1).txt");
            assert_eq!(c.file_name().unwrap(), "noext");
            assert_eq!(d.file_name().unwrap(), "noext (1)");
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
