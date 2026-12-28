//! A clip's content for the screen (development/push.md): the text of a clip the history came without, and an
//! address which reads an image (all of it, by its `<img>`) or a video and a PDF (a part at a time).
//! The viewers read with `<img>`, `fetch` and `<video>`, and must be able to stop a download: Tauri's own protocols answer
//! with the whole body, and WebKitGTK plays no video from them. So it is HTTP on 127.0.0.1, as Fixplor's relay of
//! videos, on a PC and on Android alike.
//!
//! Against other programs and pages:
//! - On 127.0.0.1 only, and not before the first address.
//! - Each clip has an address which cannot be guessed, and it reads that clip's content and nothing else.
//! - GET (and the OPTIONS before it) only. `Host` must be this relay's own (DNS rebinding), and `Origin`, when there
//!   is one, the app's own screen.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use futures_util::future::BoxFuture;
use futures_util::TryStreamExt;
use http_body_util::{combinators::UnsyncBoxBody, BodyExt, Empty, StreamBody};
use hyper::body::{Bytes, Frame, Incoming};
use hyper::header::{self, HeaderValue};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use tauri::{AppHandle, Manager, Runtime};
use tokio::net::TcpListener;
use tokio::sync::OnceCell;

/// The app's own screen: Linux; Windows and Android.
const ORIGINS: [&str; 2] = ["tauri://localhost", "http://tauri.localhost"];
/// The screen of `tauri dev`.
const DEV_ORIGIN: &str = "http://localhost:5193";
/// For asking whether the server reads parts (as the other small requests).
const SHORT: Duration = Duration::from_secs(30);

type Body = UnsyncBoxBody<Bytes, io::Error>;

/// The server's address and the client which reaches it now.
type Upstream =
    Arc<dyn Fn() -> BoxFuture<'static, Result<(String, reqwest::Client), String>> + Send + Sync>;

/// An address on this device which reads the content of the clip `id`; None when the server cannot give a part of it.
#[tauri::command]
pub async fn clip_media<R: Runtime>(
    app: AppHandle<R>,
    id: String,
) -> Result<Option<String>, String> {
    media(&app).open(&id).await
}

/// An address on this device which reads the content of the image clip `id`. An `<img>` reads all of it, so every
/// server will do, and nothing is asked of it here.
#[tauri::command]
pub async fn clip_image<R: Runtime>(app: AppHandle<R>, id: String) -> Result<String, String> {
    media(&app).address(&id).await
}

/// The content of a text clip (the history comes without the text of a large one).
#[tauri::command]
pub async fn clip_text<R: Runtime>(app: AppHandle<R>, id: String) -> Result<String, String> {
    media(&app).text(&id).await
}

fn media<R: Runtime>(app: &AppHandle<R>) -> Media {
    // The first call's one stays
    app.manage(Media::new(upstream(app.clone())));
    app.state::<Media>().inner().clone()
}

#[cfg(any(windows, target_os = "linux"))]
fn upstream<R: Runtime>(app: AppHandle<R>) -> Upstream {
    Arc::new(move || {
        let app = app.clone();
        Box::pin(async move {
            let link = app.state::<crate::server::ServerLink>();
            Ok((link.server()?, link.http()))
        })
    })
}

/// Android: the server and the proxy to it are the core's to say (as for the diagnostic log).
#[cfg(target_os = "android")]
fn upstream<R: Runtime>(app: AppHandle<R>) -> Upstream {
    type Cached = Option<(Option<String>, reqwest::Client)>;
    let cached: Arc<Mutex<Cached>> = Arc::default();
    Arc::new(move || {
        let app = app.clone();
        let cached = cached.clone();
        Box::pin(async move {
            // The call blocks
            let route =
                tauri::async_runtime::spawn_blocking(move || tauri_plugin_hub::diag::route(&app))
                    .await
                    .map_err(|e| e.to_string())??;
            if route.server_url.is_empty() {
                return Err("サーバーが設定されていません".into());
            }
            let mut cached = lock(&cached);
            let client = match &*cached {
                Some((proxy, client)) if *proxy == route.proxy_url => client.clone(),
                _ => {
                    let mut builder =
                        reqwest::Client::builder().connect_timeout(Duration::from_secs(15));
                    if let Some(url) = &route.proxy_url {
                        builder =
                            builder.proxy(reqwest::Proxy::all(url).map_err(|e| e.to_string())?);
                    }
                    let client = builder.build().map_err(|e| e.to_string())?;
                    *cached = Some((route.proxy_url, client.clone()));
                    client
                }
            };
            Ok((route.server_url, client))
        })
    })
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
struct Media(Arc<Shared>);

struct Shared {
    upstream: Upstream,
    /// The random part of an address → the clip it reads.
    clips: Mutex<HashMap<String, String>>,
    port: OnceCell<u16>,
}

impl Media {
    fn new(upstream: Upstream) -> Self {
        Self(Arc::new(Shared {
            upstream,
            clips: Mutex::default(),
            port: OnceCell::new(),
        }))
    }

    /// The request to the server for the content of the clip `id`.
    async fn data(&self, id: &str) -> Result<reqwest::RequestBuilder, String> {
        check(id)?;
        let (server, client) = (self.0.upstream)().await?;
        Ok(client.get(format!("{server}/pinohub/api/clips/{id}/data")))
    }

    async fn text(&self, id: &str) -> Result<String, String> {
        let failed = |e: reqwest::Error| format!("テキストを取得できません（{}）", e.without_url());
        let res = self.data(id).await?.send().await.map_err(failed)?;
        res.error_for_status()
            .map_err(failed)?
            .text()
            .await
            .map_err(failed)
    }

    async fn open(&self, id: &str) -> Result<Option<String>, String> {
        // One byte is asked for first: a server which does not read parts answers with the whole file, which is then
        // left unread
        let res = self
            .data(id)
            .await?
            .header(header::RANGE, "bytes=0-0")
            .timeout(SHORT)
            .send()
            .await
            .map_err(|e| format!("プレビューを取得できません（{}）", e.without_url()))?;
        match res.status() {
            StatusCode::PARTIAL_CONTENT => self.address(id).await.map(Some),
            StatusCode::OK => Ok(None),
            code => Err(format!(
                "プレビューを取得できません（HTTP {}）",
                code.as_u16()
            )),
        }
    }

    /// The address of the clip `id`: the same one each time.
    async fn address(&self, id: &str) -> Result<String, String> {
        check(id)?;
        let port = *self
            .0
            .port
            .get_or_try_init(|| start(self.0.clone()))
            .await
            .map_err(|e| format!("プレビューを取得できません（{e}）"))?;
        let mut clips = lock(&self.0.clips);
        let token = match clips.iter().find(|(_, clip)| *clip == id) {
            Some((token, _)) => token.clone(),
            None => {
                let mut bytes = [0u8; 16];
                getrandom::fill(&mut bytes)
                    .map_err(|e| format!("プレビューを取得できません（{e}）"))?;
                let token = format!("{:032x}", u128::from_ne_bytes(bytes));
                clips.insert(token.clone(), id.to_owned());
                token
            }
        };
        Ok(format!("http://127.0.0.1:{port}/{token}"))
    }
}

/// Nothing but an ID: it goes into the path of the request to the server.
fn check(id: &str) -> Result<(), String> {
    if (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Ok(())
    } else {
        Err("クリップの ID が不正です".into())
    }
}

async fn start(shared: Arc<Shared>) -> io::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    tokio::spawn(accept(listener, Media(shared), format!("127.0.0.1:{port}")));
    Ok(port)
}

async fn accept(listener: TcpListener, media: Media, host: String) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            // Not to spin while accepting fails (no file descriptors)
            tokio::time::sleep(Duration::from_millis(200)).await;
            continue;
        };
        let (media, host) = (media.clone(), host.clone());
        tokio::spawn(async move {
            let service = service_fn(move |request| {
                let (media, host) = (media.clone(), host.clone());
                async move { Ok::<_, std::convert::Infallible>(answer(&media, &host, request).await) }
            });
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(Duration::from_secs(10))
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

fn status(code: StatusCode) -> Response<Body> {
    let mut response = Response::new(
        Empty::<Bytes>::new()
            .map_err(|never| match never {})
            .boxed_unsync(),
    );
    *response.status_mut() = code;
    response
}

async fn answer(media: &Media, host: &str, request: Request<Incoming>) -> Response<Body> {
    let headers = request.headers();
    if headers.get(header::HOST).and_then(|v| v.to_str().ok()) != Some(host) {
        return status(StatusCode::FORBIDDEN);
    }
    let origin = match headers.get(header::ORIGIN) {
        None => None,
        Some(v)
            if v.to_str()
                .is_ok_and(|v| ORIGINS.contains(&v) || (tauri::is_dev() && v == DEV_ORIGIN)) =>
        {
            Some(v.clone())
        }
        Some(_) => return status(StatusCode::FORBIDDEN),
    };
    let mut response = match *request.method() {
        Method::GET => read(media, request.uri().path(), headers.get(header::RANGE)).await,
        // Asked before a request with `Range` from the screen's origin
        Method::OPTIONS => {
            let mut response = status(StatusCode::NO_CONTENT);
            let headers = response.headers_mut();
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("Range"),
            );
            headers.insert(
                "access-control-allow-private-network",
                HeaderValue::from_static("true"),
            );
            response
        }
        _ => status(StatusCode::METHOD_NOT_ALLOWED),
    };
    if let Some(origin) = origin {
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static("Accept-Ranges, Content-Length, Content-Range, Content-Type"),
        );
    }
    response
}

/// The content of the clip of the address `path`, passed on as it comes: when the screen stops reading, the download
/// from the server stops too.
async fn read(media: &Media, path: &str, range: Option<&HeaderValue>) -> Response<Body> {
    let id = lock(&media.0.clips)
        .get(path.trim_start_matches('/'))
        .cloned();
    let Some(id) = id else {
        return status(StatusCode::NOT_FOUND);
    };
    let Ok(mut request) = media.data(&id).await else {
        return status(StatusCode::BAD_GATEWAY);
    };
    if let Some(range) = range {
        request = request.header(header::RANGE, range.clone());
    }
    let Ok(res) = request.send().await else {
        return status(StatusCode::BAD_GATEWAY);
    };
    // A server which does not read parts would send the whole file for every part asked for
    if range.is_some() && res.status() == StatusCode::OK {
        return status(StatusCode::NOT_IMPLEMENTED);
    }
    let code = res.status();
    let mut headers = hyper::HeaderMap::new();
    for name in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
        header::CONTENT_DISPOSITION,
    ] {
        if let Some(value) = res.headers().get(&name) {
            headers.insert(name, value.clone());
        }
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    let body = StreamBody::new(
        res.bytes_stream()
            .map_ok(Frame::data)
            .map_err(io::Error::other),
    );
    let mut response = Response::new(BodyExt::boxed_unsync(body));
    *response.status_mut() = code;
    *response.headers_mut() = headers;
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    const CONTENT: &[u8] = b"0123456789";

    /// A server with one clip; `ranges`: whether it reads parts.
    async fn server(ranges: Arc<AtomicBool>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let ranges = ranges.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |request: Request<Incoming>| {
                        let ranges = ranges.load(Ordering::Relaxed);
                        async move {
                            if request.uri().path() != "/pinohub/api/clips/01ABC/data" {
                                return Ok::<_, std::convert::Infallible>(status(
                                    StatusCode::NOT_FOUND,
                                ));
                            }
                            let part = ranges && request.headers().contains_key(header::RANGE);
                            let data: &'static [u8] = if part { &CONTENT[2..5] } else { CONTENT };
                            let frames = futures_util::stream::iter([Ok::<_, io::Error>(
                                Frame::data(Bytes::from_static(data)),
                            )]);
                            let mut res =
                                Response::new(BodyExt::boxed_unsync(StreamBody::new(frames)));
                            if part {
                                *res.status_mut() = StatusCode::PARTIAL_CONTENT;
                                res.headers_mut().insert(
                                    header::CONTENT_RANGE,
                                    HeaderValue::from_static("bytes 2-4/10"),
                                );
                            }
                            res.headers_mut().insert(
                                header::CONTENT_TYPE,
                                HeaderValue::from_static("video/mp4"),
                            );
                            Ok(res)
                        }
                    });
                    let _ = http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        url
    }

    async fn relay(ranges: Arc<AtomicBool>) -> Media {
        let url = server(ranges).await;
        Media::new(Arc::new(move || {
            let url = url.clone();
            Box::pin(async move { Ok((url, reqwest::Client::new())) })
        }))
    }

    #[tokio::test]
    async fn reads_a_part_of_one_clip() {
        let media = relay(Arc::new(AtomicBool::new(true))).await;
        let url = media.open("01ABC").await.unwrap().unwrap();
        // The same clip keeps its address
        assert_eq!(media.open("01ABC").await.unwrap(), Some(url.clone()));
        let res = reqwest::Client::new()
            .get(&url)
            .header("range", "bytes=2-4")
            .header("origin", "http://tauri.localhost")
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 206);
        assert_eq!(res.headers()["content-range"], "bytes 2-4/10");
        assert_eq!(res.headers()["content-type"], "video/mp4");
        assert_eq!(res.headers()["x-content-type-options"], "nosniff");
        assert_eq!(
            res.headers()["access-control-allow-origin"],
            "http://tauri.localhost"
        );
        assert_eq!(res.bytes().await.unwrap().as_ref(), b"234");
        // Without Range, all of it
        let res = reqwest::get(&url).await.unwrap();
        assert_eq!(res.status(), 200);
        assert_eq!(res.bytes().await.unwrap().as_ref(), CONTENT);
    }

    #[tokio::test]
    async fn does_not_send_a_whole_file_for_a_part() {
        let ranges = Arc::new(AtomicBool::new(false));
        let media = relay(ranges.clone()).await;
        // A server which does not read parts: no address
        assert_eq!(media.open("01ABC").await.unwrap(), None);
        // One which stops reading them after an address was given
        ranges.store(true, Ordering::Relaxed);
        let url = media.open("01ABC").await.unwrap().unwrap();
        ranges.store(false, Ordering::Relaxed);
        let res = reqwest::Client::new()
            .get(&url)
            .header("range", "bytes=0-0")
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 501);
        assert!(res.bytes().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn answers_nothing_else() {
        let media = relay(Arc::new(AtomicBool::new(true))).await;
        let url = media.open("01ABC").await.unwrap().unwrap();
        let client = reqwest::Client::new();
        let base = url.rsplit_once('/').unwrap().0.to_owned();
        for (request, expected) in [
            (client.get(format!("{base}/01ABC")), 404),
            (client.get(format!("{base}/")), 404),
            (client.post(&url), 405),
            (client.get(&url).header("origin", "http://example.com"), 403),
            (client.get(&url).header("host", "example.com"), 403),
        ] {
            assert_eq!(request.send().await.unwrap().status(), expected);
        }
        // Not an ID, or a clip the server does not have
        for id in ["", "../me", "a/b", "a?b", "02XYZ"] {
            assert!(media.open(id).await.is_err(), "{id}");
            assert!(media.text(id).await.is_err(), "{id}");
        }
        for id in ["", "../me", "a/b", "a?b"] {
            assert!(media.address(id).await.is_err(), "{id}");
        }
    }

    #[tokio::test]
    async fn reads_an_image_from_any_server() {
        // One which does not read parts
        let media = relay(Arc::new(AtomicBool::new(false))).await;
        let url = media.address("01ABC").await.unwrap();
        assert_eq!(media.address("01ABC").await.unwrap(), url);
        // As an `<img>` asks: without Range and without Origin
        let res = reqwest::get(&url).await.unwrap();
        assert_eq!(res.status(), 200);
        assert_eq!(res.bytes().await.unwrap().as_ref(), CONTENT);
    }

    #[tokio::test]
    async fn reads_the_text_of_a_clip() {
        // With and without a server which reads parts
        for ranges in [false, true] {
            let media = relay(Arc::new(AtomicBool::new(ranges))).await;
            assert_eq!(media.text("01ABC").await.unwrap(), "0123456789");
        }
    }
}
