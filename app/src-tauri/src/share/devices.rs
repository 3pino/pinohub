//! The user's own devices on the tailnet: the only ones which can be controlled (development/share.md). The
//! server is not asked: what it says about a device is not trusted.
//!
//! A node is the user's own when its user is this node's, it is of the same tailnet (the MagicDNS domain), it was
//! not shared into the tailnet, and it has no tag.

use crate::tunnel::{CoreApi, Tunnel, UserSource};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use serde::Serialize;
use serde_json::Value;
use std::net::IpAddr;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

/// What Tailscale calls the user of a node with tags.
const TAGGED: &str = "tagged-devices";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Node {
    /// The node's stable ID.
    pub id: String,
    /// The first label of its DNS name, which no other node of the tailnet has.
    pub name: String,
    pub ip: IpAddr,
    pub online: bool,
    pub os: String,
}

#[derive(Debug, PartialEq)]
pub struct Tailnet {
    /// This node's stable ID.
    pub me: String,
    /// The other nodes of the user.
    pub devices: Vec<Node>,
}

const NOT_CONNECTED: &str = "tailnet に接続していません";
const NO_USER: &str = "このデバイスのユーザーが分かりません";
/// The elevated core set up before does not write who its user is (tunnel/elevated.rs).
const NEEDS_ADMIN: &str = "管理者権限が必要です";

/// This node and the user's other nodes. With `only`, no node but that one is asked for.
pub async fn tailnet(tunnel: &Tunnel, only: Option<&str>) -> Result<Tailnet, String> {
    if let Some(api) = tunnel.core_api() {
        return from_core(tunnel, &api, only).await;
    }
    from_os().await
}

/// The node `id` as it is now, if it is still one of the user's.
pub async fn own_device(tunnel: &Tunnel, id: &str) -> Result<Option<Node>, String> {
    let tailnet = tailnet(tunnel, Some(id)).await?;
    Ok(tailnet.devices.into_iter().find(|node| node.id == id))
}

/// What `api tailscale peer show` prints about a node.
#[derive(Debug, Default, PartialEq)]
struct Shown {
    id: String,
    dns: String,
    user: String,
    os: String,
    ip: Option<IpAddr>,
    online: bool,
    sharee: bool,
}

fn shown(text: &str) -> Shown {
    let mut node = Shown::default();
    for line in text.lines() {
        let Some((label, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        let value = if value == "-" { "" } else { value };
        match label.trim() {
            "Stable ID" => node.id = value.to_owned(),
            "DNS name" => node.dns = value.trim_end_matches('.').to_owned(),
            // `login (display name)`
            "User" => node.user = value.split(" (").next().unwrap_or_default().to_owned(),
            "OS" => node.os = value.to_lowercase(),
            "IPs" => {
                node.ip = value
                    .split(',')
                    .filter_map(|ip| ip.trim().parse::<IpAddr>().ok())
                    .min_by_key(|ip| !ip.is_ipv4())
            }
            "Online" => node.online = value == "yes",
            "Sharee node" => node.sharee = value == "yes",
            _ => {}
        }
    }
    node
}

/// `pixel.tail1234.ts.net` → (`pixel`, `tail1234.ts.net`).
fn split_dns(dns: &str) -> Option<(&str, &str)> {
    let (name, domain) = dns.trim_end_matches('.').split_once('.')?;
    (!name.is_empty() && !domain.is_empty()).then_some((name, domain))
}

/// The node, if it is the user's own: `user` is this node's user, `domain` this tailnet's.
fn own(node: &Shown, user: &str, domain: &str) -> Option<Node> {
    let (name, its_domain) = split_dns(&node.dns)?;
    let theirs = node.user != user || node.sharee || !its_domain.eq_ignore_ascii_case(domain);
    if theirs || user.is_empty() || user == TAGGED || node.id.is_empty() {
        return None;
    }
    Some(Node {
        id: node.id.clone(),
        name: name.to_owned(),
        ip: node.ip?,
        online: node.online,
        os: node.os.clone(),
    })
}

/// The login of the node `me`, from the core's state: the core's API does not say who this node's user is. Only a
/// profile of this very node counts: the state can be of an earlier login.
fn state_login(state: &str, me: &str) -> Option<String> {
    let state: Value = serde_json::from_str(state).ok()?;
    let profiles = BASE64.decode(state.get("_profiles")?.as_str()?).ok()?;
    let profiles: Value = serde_json::from_slice(&profiles).ok()?;
    node_login(profiles.as_object()?.values(), "/UserProfile/LoginName", me)
}

/// The same from the elevated core's `logins.json` (tunnel/elevated.rs).
fn written_login(text: &str, me: &str) -> Option<String> {
    let rows: Value = serde_json::from_str(text).ok()?;
    node_login(rows.as_array()?.iter(), "/LoginName", me)
}

/// The login of the rows of the node `me`, if they all say the same.
fn node_login<'a>(rows: impl Iterator<Item = &'a Value>, login: &str, me: &str) -> Option<String> {
    let mut logins = rows
        .filter(|row| row.get("NodeID").and_then(Value::as_str) == Some(me))
        .filter_map(|row| row.pointer(login)?.as_str());
    let first = logins.next()?;
    let agreed = logins.all(|other| other == first);
    (agreed && !first.is_empty() && first != TAGGED && !me.is_empty()).then(|| first.to_owned())
}

fn read_login(user: &UserSource, me: &str) -> Option<String> {
    let read = |file: &Path| std::fs::read_to_string(file).ok();
    match user {
        UserSource::State(dir) => state_login(&read(&dir.join("tailscaled.state"))?, me),
        UserSource::Logins(file) => written_login(&read(file)?, me),
    }
}

async fn from_core(tunnel: &Tunnel, api: &CoreApi, only: Option<&str>) -> Result<Tailnet, String> {
    let status = tunnel.status();
    if status.self_ip.is_empty() {
        return Err(NOT_CONNECTED.into());
    }
    let me = api
        .ask(&["peer", "show", &status.self_ip])
        .await
        .map(|text| shown(&text))
        .ok_or(NOT_CONNECTED)?;
    // "outdated": the elevated core of an earlier setup
    let unknown = if status.tun == "outdated" {
        NEEDS_ADMIN
    } else {
        NO_USER
    };
    let login = read_login(&api.user, &me.id).ok_or(unknown)?;
    let (_, domain) = split_dns(&me.dns).ok_or(NOT_CONNECTED)?;
    let asked: Vec<String> = match only {
        Some(id) => vec![id.to_owned()],
        None => status.peers.iter().map(|peer| peer.ip.clone()).collect(),
    };
    let answers = futures_util::future::join_all(
        asked
            .iter()
            .map(|node| async move { api.ask(&["peer", "show", node.as_str()]).await }),
    )
    .await;
    let devices = answers
        .into_iter()
        .flatten()
        .filter_map(|text| own(&shown(&text), &login, domain))
        .filter(|node| node.id != me.id)
        .collect();
    Ok(Tailnet { me: me.id, devices })
}

/// The same from `tailscale status --json`, for a PC which uses the OS's Tailscale.
fn os_status(text: &str) -> Result<Tailnet, String> {
    let status: Value = serde_json::from_str(text).map_err(|_| NOT_CONNECTED)?;
    let string = |node: &Value, key: &str| {
        node.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let tagged = |node: &Value| {
        node.get("Tags")
            .and_then(Value::as_array)
            .is_some_and(|tags| !tags.is_empty())
    };
    let me = status.get("Self").ok_or(NOT_CONNECTED)?;
    let id = string(me, "ID");
    let user = me.get("UserID").and_then(Value::as_i64).ok_or(NO_USER)?;
    if tagged(me) || id.is_empty() {
        return Err(NO_USER.into());
    }
    let dns = string(me, "DNSName");
    let (_, domain) = split_dns(&dns).ok_or(NOT_CONNECTED)?;
    let peers = status.get("Peer").and_then(Value::as_object);
    let devices = peers
        .into_iter()
        .flat_map(|peers| peers.values())
        .filter(|peer| peer.get("UserID").and_then(Value::as_i64) == Some(user))
        .filter(|peer| !tagged(peer) && peer.get("ShareeNode") != Some(&Value::Bool(true)))
        .filter_map(|peer| {
            let dns = string(peer, "DNSName");
            let (name, its_domain) = split_dns(&dns)?;
            let ip = peer
                .get("TailscaleIPs")?
                .as_array()?
                .iter()
                .filter_map(|ip| ip.as_str()?.parse::<IpAddr>().ok())
                .min_by_key(|ip| !ip.is_ipv4())?;
            let peer_id = string(peer, "ID");
            (its_domain.eq_ignore_ascii_case(domain) && !peer_id.is_empty()).then(|| Node {
                id: peer_id,
                name: name.to_owned(),
                ip,
                online: peer.get("Online") == Some(&Value::Bool(true)),
                os: string(peer, "OS").to_lowercase(),
            })
        })
        .collect();
    Ok(Tailnet { me: id, devices })
}

async fn from_os() -> Result<Tailnet, String> {
    let program = if cfg!(windows) {
        r"C:\Program Files\Tailscale\tailscale.exe"
    } else {
        "tailscale"
    };
    tauri_kit::session_end::check().map_err(|e| e.to_string())?;
    let mut command = tokio::process::Command::new(program);
    command
        .args(["status", "--json"])
        .stdin(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    let output = tokio::time::timeout(Duration::from_secs(10), command.output())
        .await
        .map_err(|_| NOT_CONNECTED)?
        .map_err(|_| NOT_CONNECTED)?;
    if !output.status.success() {
        return Err(NOT_CONNECTED.into());
    }
    os_status(&String::from_utf8_lossy(&output.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOWN: &str = "ts\n  DNS name:      pixel.tail1.ts.net\n  Host name:     Pixel 9\n  \
        Stable ID:     nPIXEL\n  User:          alice@github (Alice)\n  OS:            android\n  \
        IPs:           fd7a:115c:a1e0::2, 100.64.0.2\n  Online:        yes\n  Sharee node:   no\n";

    fn node(id: &str, user: &str, dns: &str) -> Shown {
        Shown {
            id: id.into(),
            user: user.into(),
            dns: dns.into(),
            ip: Some("100.64.0.9".parse().unwrap()),
            ..Shown::default()
        }
    }

    #[test]
    fn what_the_core_shows_of_a_node_is_read() {
        let pixel = own(&shown(SHOWN), "alice@github", "tail1.ts.net").unwrap();
        assert_eq!(
            pixel,
            Node {
                id: "nPIXEL".into(),
                name: "pixel".into(),
                ip: "100.64.0.2".parse().unwrap(),
                online: true,
                os: "android".into(),
            }
        );
    }

    #[test]
    fn only_the_users_own_untagged_nodes_of_this_tailnet_count() {
        let ours = node("n1", "alice@github", "a.tail1.ts.net");
        assert!(own(&ours, "alice@github", "tail1.ts.net").is_some());
        // Another user, a tagged node, one shared into the tailnet, one the tailnet was shared with
        assert!(own(&ours, "bob@github", "tail1.ts.net").is_none());
        let tagged = node("n2", TAGGED, "b.tail1.ts.net");
        assert!(own(&tagged, TAGGED, "tail1.ts.net").is_none());
        assert!(own(&ours, "alice@github", "tail2.ts.net").is_none());
        let mut sharee = ours;
        sharee.sharee = true;
        assert!(own(&sharee, "alice@github", "tail1.ts.net").is_none());
        assert!(own(&node("n3", "", "c.tail1.ts.net"), "", "tail1.ts.net").is_none());
    }

    fn state(profiles: &str) -> String {
        serde_json::json!({
            "_current-profile": BASE64.encode("profile-1"),
            "_profiles": BASE64.encode(profiles),
        })
        .to_string()
    }

    #[test]
    fn the_login_is_the_one_of_this_nodes_profile() {
        let profiles = r#"{"1":{"NodeID":"nOLD","UserProfile":{"LoginName":"bob@github"}},
            "2":{"NodeID":"nME","UserProfile":{"LoginName":"alice@github"}}}"#;
        assert_eq!(
            state_login(&state(profiles), "nME").as_deref(),
            Some("alice@github")
        );
        assert_eq!(state_login(&state(profiles), "nNEW"), None);
        let tagged = r#"{"1":{"NodeID":"nME","UserProfile":{"LoginName":"tagged-devices"}}}"#;
        assert_eq!(state_login(&state(tagged), "nME"), None);
        assert_eq!(state_login("{}", "nME"), None);
    }

    #[test]
    fn the_login_of_the_elevated_core_is_the_one_written_for_this_node() {
        let rows = r#"[{"NodeID":"nOLD","LoginName":"bob@github"},{"NodeID":"nME","LoginName":"alice@github"}]"#;
        assert_eq!(written_login(rows, "nME").as_deref(), Some("alice@github"));
        assert_eq!(written_login(rows, "nNEW"), None);
        let two = r#"[{"NodeID":"nME","LoginName":"a@x"},{"NodeID":"nME","LoginName":"b@x"}]"#;
        assert_eq!(written_login(two, "nME"), None);
        assert_eq!(written_login("[]", "nME"), None);
    }

    #[test]
    fn the_os_tailscale_says_who_is_whose() {
        let status = serde_json::json!({
            "Self": {"ID": "nME", "UserID": 7, "DNSName": "pc.tail1.ts.net."},
            "Peer": {
                "k1": {"ID": "n1", "UserID": 7, "DNSName": "pixel.tail1.ts.net.", "OS": "android",
                       "TailscaleIPs": ["100.64.0.2", "fd7a::2"], "Online": true},
                "k2": {"ID": "n2", "UserID": 8, "DNSName": "bob.tail1.ts.net.", "TailscaleIPs": ["100.64.0.3"]},
                "k3": {"ID": "n3", "UserID": 7, "DNSName": "server.tail1.ts.net.", "Tags": ["tag:server"],
                       "TailscaleIPs": ["100.64.0.4"]},
                "k4": {"ID": "n4", "UserID": 7, "DNSName": "pc.other.ts.net.", "TailscaleIPs": ["100.64.0.5"]},
                "k5": {"ID": "n5", "UserID": 7, "DNSName": "s.tail1.ts.net.", "ShareeNode": true,
                       "TailscaleIPs": ["100.64.0.6"]},
            },
        })
        .to_string();
        let tailnet = os_status(&status).unwrap();
        assert_eq!(tailnet.me, "nME");
        let ids: Vec<&str> = tailnet.devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["n1"]);
        let tagged = serde_json::json!({"Self": {"ID": "nME", "UserID": 7, "Tags": ["tag:x"],
            "DNSName": "pc.tail1.ts.net."}});
        assert!(os_status(&tagged.to_string()).is_err());
    }
}
