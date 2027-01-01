//! The messages between pinohub and 3pino Works Server (pino-works-server, crates/pinohub), and the
//! paths of its HTTP API. The same as the Kotlin side (push/PushProtocol.kt, push/ClipRequests.kt):
//!
//! ```text
//! pinohub -> {"type":"hello","device":"<id>","name":"my-pc","platform":"linux"}
//! server  -> {"type":"ready","login":"alice@github","name":"alice"}
//! server  -> {"type":"msg","seq":12,"app":"disnans","data":{...},"at":1765400000000}
//! pinohub -> {"type":"ack","seq":12}
//! pinohub -> {"type":"peer","to":"<id>","data":{...}}          (to another device of the user)
//! server  -> {"type":"peer","from":"<id>","name":"Pixel","data":{...}}
//! server  -> {"type":"peer_gone","to":"<id>"}
//! ```

use crate::apps::versions::Versions;
use serde_json::{json, Value};

pub const WS_PATH: &str = "/pinohub/api/ws";

#[derive(Debug, PartialEq)]
pub enum Incoming {
    /// `peer`: the server hands `peer` messages on.
    Ready { login: String, peer: bool },
    Msg { seq: i64, app: String, at: i64, data: Value },
    Peer { from: String, name: String, data: Value },
    PeerGone { to: String },
    Error { message: String },
    Unknown,
}

/// The server's address as typed (`host:8100`, `http://host:8100/`, `https://host.ts.net`) ->
/// `http://host:8100` / `https://host.ts.net`. Empty stays empty; `None`: not an address.
pub fn normalize_server(input: &str) -> Option<String> {
    let s = input.trim();
    if s.is_empty() {
        return Some(String::new());
    }
    let (scheme, rest) = match s.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => ("http".to_owned(), s),
    };
    if scheme != "http" && scheme != "https" {
        return None;
    }
    if rest.contains(['?', '#', '@']) || rest.chars().any(char::is_whitespace) {
        return None;
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix("/pinohub").unwrap_or(path);
    if !path.is_empty() {
        return None;
    }
    let (host, port) = split_host_port(authority)?;
    if host.is_empty() {
        return None;
    }
    let host = host.to_ascii_lowercase();
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host
    };
    Some(match port {
        Some(p) => format!("{scheme}://{host}:{p}"),
        None => format!("{scheme}://{host}"),
    })
}

/// The host is returned without brackets.
fn split_host_port(authority: &str) -> Option<(&str, Option<u16>)> {
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        return match after {
            "" => Some((host, None)),
            _ => Some((host, Some(port(after.strip_prefix(':')?)?))),
        };
    }
    match authority.split_once(':') {
        None => Some((authority, None)),
        Some((host, p)) => {
            if host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
            {
                Some((host, Some(port(p)?)))
            } else {
                None
            }
        }
    }
}

fn port(s: &str) -> Option<u16> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u16>().ok().filter(|p| *p > 0)
}

pub fn ws_url(server: &str) -> String {
    let rest = server.strip_prefix("http").unwrap_or(server);
    format!("ws{rest}{WS_PATH}")
}

pub fn api_url(server: &str, path: &str) -> String {
    format!("{server}/pinohub/api/{path}")
}

pub fn hello(device: &str, name: &str, platform: &str, installed: &Versions) -> String {
    json!({
        "type": "hello",
        "device": device,
        "name": name,
        "platform": platform,
        "os": installed.os,
        "apps": installed.apps,
    })
    .to_string()
}

pub fn ack(seq: i64) -> String {
    json!({"type": "ack", "seq": seq}).to_string()
}

/// A message to another device of the user, handed on only while it is connected.
pub fn peer(to: &str, data: &Value) -> String {
    json!({"type": "peer", "to": to, "data": data}).to_string()
}

/// An app's message to its part of the server, sent on the app's behalf.
pub fn up(app: &str, data: &Value) -> String {
    json!({"type": "up", "app": app, "data": data}).to_string()
}

pub fn parse(text: &str) -> Incoming {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return Incoming::Unknown;
    };
    let str_of = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    match v.get("type").and_then(Value::as_str) {
        Some("ready") => Incoming::Ready {
            login: str_of("login"),
            peer: v.get("peer").and_then(Value::as_bool).unwrap_or(false),
        },
        Some("peer") if !str_of("from").is_empty() => Incoming::Peer {
            from: str_of("from"),
            name: str_of("name"),
            data: v.get("data").cloned().unwrap_or_default(),
        },
        Some("peer_gone") => Incoming::PeerGone { to: str_of("to") },
        Some("msg") => {
            let seq = v.get("seq").and_then(Value::as_i64).unwrap_or(-1);
            let app = str_of("app");
            if seq < 0 || app.is_empty() {
                return Incoming::Unknown;
            }
            let data = match v.get("data") {
                Some(d @ Value::Object(_)) => d.clone(),
                _ => json!({}),
            };
            let at = v.get("at").and_then(Value::as_i64).unwrap_or(0);
            Incoming::Msg { seq, app, at, data }
        }
        Some("error") => Incoming::Error {
            message: str_of("message"),
        },
        _ => Incoming::Unknown,
    }
}

const ID_CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// 32 characters of `A-Za-z0-9_-` (192 bits), from 32 random bytes.
pub fn device_id_from(bytes: [u8; 32]) -> String {
    bytes
        .iter()
        .map(|b| ID_CHARS[(b & 63) as usize] as char)
        .collect()
}

/// The query of `POST clips` (to send a clip); `to` empty: only the user's own devices.
pub fn create_query<'a>(
    kind: &'a str,
    to: &[String],
    name: &'a str,
    mime: &'a str,
    device: &'a str,
) -> [(&'static str, String); 5] {
    let mut seen: Vec<&str> = Vec::new();
    for t in to.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
        if !seen.contains(&t) {
            seen.push(t);
        }
    }
    [
        ("kind", kind.to_owned()),
        ("to", seen.join(",")),
        ("name", name.to_owned()),
        ("mime", mime.to_owned()),
        ("device", device.to_owned()),
    ]
}

/// `clips/<id>` or `clips/<id>/data`. Only IDs the server makes (ULID); `None` for anything else.
pub fn clip_path(id: &str, data: bool) -> Option<String> {
    let ok = (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric());
    ok.then(|| format!("clips/{id}{}", if data { "/data" } else { "" }))
}

/// Texts are sent as `text`, not by this.
pub fn kind_of(mime: &str) -> &'static str {
    if mime.to_ascii_lowercase().starts_with("image/") {
        "image"
    } else {
        "file"
    }
}

/// By the extension: a PC has no other way to tell.
pub fn mime_of(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "txt" | "md" | "log" => "text/plain",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "json" => "application/json",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "apk" => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_normalized_like_android() {
        assert_eq!(normalize_server("").as_deref(), Some(""));
        assert_eq!(normalize_server("  ").as_deref(), Some(""));
        assert_eq!(
            normalize_server("host:8100").as_deref(),
            Some("http://host:8100")
        );
        assert_eq!(
            normalize_server("http://host:8100/").as_deref(),
            Some("http://host:8100")
        );
        assert_eq!(
            normalize_server("HTTPS://Host.ts.net").as_deref(),
            Some("https://host.ts.net")
        );
        assert_eq!(
            normalize_server("http://host:8100/pinohub/").as_deref(),
            Some("http://host:8100")
        );
        assert_eq!(
            normalize_server("100.64.0.1:8100").as_deref(),
            Some("http://100.64.0.1:8100")
        );
        assert_eq!(
            normalize_server("http://[fd7a::1]:8100").as_deref(),
            Some("http://[fd7a::1]:8100")
        );
    }

    #[test]
    fn what_is_not_a_server_address_is_refused() {
        for bad in [
            "ftp://host",
            "http://host:8100/other",
            "http://host?x=1",
            "http://host#a",
            "http://user@host",
            "http://:8100",
            "host:port",
            "host:0",
            "host:99999",
            "a b",
        ] {
            assert_eq!(normalize_server(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_websocket_follows_the_scheme() {
        assert_eq!(ws_url("http://host:8100"), "ws://host:8100/pinohub/api/ws");
        assert_eq!(
            ws_url("https://host.ts.net"),
            "wss://host.ts.net/pinohub/api/ws"
        );
        assert_eq!(
            api_url("http://h:1", "clips"),
            "http://h:1/pinohub/api/clips"
        );
    }

    #[test]
    fn the_server_messages_are_read() {
        assert_eq!(
            parse(r#"{"type":"ready","login":"alice@github","name":"alice","up":true}"#),
            Incoming::Ready {
                login: "alice@github".into(),
                peer: false
            }
        );
        assert_eq!(
            parse(r#"{"type":"ready","login":"a","peer":true}"#),
            Incoming::Ready {
                login: "a".into(),
                peer: true
            }
        );
        assert_eq!(
            parse(r#"{"type":"peer","from":"abc","name":"Pixel","data":{"t":"x"}}"#),
            Incoming::Peer {
                from: "abc".into(),
                name: "Pixel".into(),
                data: json!({"t": "x"})
            }
        );
        assert_eq!(
            parse(r#"{"type":"peer_gone","to":"abc"}"#),
            Incoming::PeerGone { to: "abc".into() }
        );
        assert_eq!(
            parse(r#"{"type":"msg","seq":12,"app":"pinohub","data":{"type":"test"},"at":1}"#),
            Incoming::Msg {
                seq: 12,
                app: "pinohub".into(),
                at: 1,
                data: json!({"type": "test"})
            }
        );
        assert_eq!(
            parse(r#"{"type":"msg","seq":12,"app":"","data":{}}"#),
            Incoming::Unknown
        );
        assert_eq!(parse(r#"{"type":"msg","app":"x"}"#), Incoming::Unknown);
        assert_eq!(
            parse(r#"{"type":"error","message":"no"}"#),
            Incoming::Error {
                message: "no".into()
            }
        );
        assert_eq!(parse("not json"), Incoming::Unknown);
        let installed = Versions {
            os: "Ubuntu 26.04 LTS".into(),
            apps: [("disnans".to_owned(), "0.2.107".to_owned())].into(),
        };
        let hello: Value = serde_json::from_str(&hello("id", "pc", "linux", &installed)).unwrap();
        assert_eq!(
            hello,
            json!({"type": "hello", "device": "id", "name": "pc", "platform": "linux",
                "os": "Ubuntu 26.04 LTS", "apps": {"disnans": "0.2.107"}})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&ack(3)).unwrap(),
            json!({"type": "ack", "seq": 3})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&up("offsave", &json!({"n": 1}))).unwrap(),
            json!({"type": "up", "app": "offsave", "data": {"n": 1}})
        );
    }

    #[test]
    fn a_device_id_is_32_safe_characters() {
        let id = device_id_from([255; 32]);
        assert_eq!(id.len(), 32);
        assert!(id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        assert_eq!(&device_id_from([0; 32])[..1], "A");
    }

    #[test]
    fn the_clip_requests() {
        let q = create_query(
            "text",
            &[" bob ".into(), "".into(), "bob".into(), "carol".into()],
            "",
            "text/plain",
            "dev",
        );
        assert_eq!(q[1], ("to", "bob,carol".to_owned()));
        assert_eq!(q[0], ("kind", "text".to_owned()));
        assert_eq!(clip_path("01JABC", false).as_deref(), Some("clips/01JABC"));
        assert_eq!(
            clip_path("01JABC", true).as_deref(),
            Some("clips/01JABC/data")
        );
        assert_eq!(clip_path("../x", false), None);
        assert_eq!(clip_path("", false), None);
        assert_eq!(kind_of("IMAGE/png"), "image");
        assert_eq!(kind_of("application/pdf"), "file");
        assert_eq!(mime_of("写真.JPG"), "image/jpeg");
        assert_eq!(mime_of("noext"), "application/octet-stream");
    }
}
