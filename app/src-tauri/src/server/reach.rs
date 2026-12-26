//! What the apps on this PC are told of the tailnet (development/link.md): its state, whether the server's device
//! is online, and what is wrong with the route from this PC. No device's name or address leaves pinohub.

use crate::tunnel::TunnelStatus;

const NEEDS_ADMIN: &str = "Pinohub に管理者権限が必要";
const NO_TAILNET: &str = "Pinohub の tailnet に接続できません";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reach {
    /// `off`, `starting`, `login`, `approval`, `running`, or `os` (the OS's Tailscale, or its network, carries the
    /// traffic).
    pub tailnet: &'static str,
    /// `online`, `offline` or `unknown`.
    pub server_peer: &'static str,
    /// What keeps the other applications from the tailnet, as an app shows it; empty when nothing does.
    pub problem: &'static str,
}

impl Reach {
    pub fn of(t: &TunnelStatus, url: &str) -> Self {
        let tailnet = match t.state {
            // "error": the core ended and is started again after a wait. It is not stopped: an app waits
            "starting" | "error" => "starting",
            "login" => "login",
            "approval" => "approval",
            "running" => "running",
            // The OS's Tailscale runs, or there is no core in this build
            "conflict" | "missing" => "os",
            // Switched off
            _ => "off",
        };
        let problem = match t.tun {
            _ if matches!(tailnet, "off" | "os") => "",
            "setup" => NEEDS_ADMIN,
            // Linux without the capability, Windows with a user who is no administrator
            "unavailable" if t.tun_note.contains("管理者") => NEEDS_ADMIN,
            "unavailable" => NO_TAILNET,
            _ => "",
        };
        Self {
            tailnet,
            server_peer: server_peer(t, url),
            problem,
        }
    }
}

/// The device of [url]'s host, by its tailnet address, its full name or (a host without a dot) its short name.
fn server_peer(t: &TunnelStatus, url: &str) -> &'static str {
    let normal = |name: &str| {
        name.trim_matches(['[', ']'])
            .trim_end_matches('.')
            .to_lowercase()
    };
    if t.state != "running" {
        return "unknown";
    }
    let Some(host) = reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(normal))
        .filter(|h| !h.is_empty())
    else {
        return "unknown";
    };
    let short = !host.contains(['.', ':']);
    let is_host = |name: &str| {
        let name = normal(name);
        name == host || (short && name.split('.').next() == Some(host.as_str()))
    };
    // The server runs on this PC
    if t.self_ip == host || is_host(&t.self_dns) {
        return "online";
    }
    let mut found = "unknown";
    for p in &t.peers {
        let name = if p.dns.is_empty() { &p.name } else { &p.dns };
        if p.ip == host || is_host(name) {
            if p.online {
                return "online";
            }
            found = "offline";
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tunnel::Peer;

    fn peer(name: &str, online: bool, ip: &str, dns: &str) -> Peer {
        Peer {
            name: name.into(),
            online,
            ip: ip.into(),
            dns: dns.into(),
            ..Peer::default()
        }
    }

    fn running() -> TunnelStatus {
        TunnelStatus {
            state: "running",
            tun: "on",
            self_ip: "100.64.0.1".into(),
            self_dns: "me.tail1.ts.net".into(),
            peers: vec![
                peer("server", true, "100.64.0.2", "server.tail1.ts.net"),
                peer("nas", false, "100.64.0.3", "nas.tail1.ts.net"),
                peer("plain", true, "100.64.0.4", ""),
            ],
            ..TunnelStatus::default()
        }
    }

    #[test]
    fn the_servers_device_is_found_by_address_or_name() {
        let of = |url| Reach::of(&running(), url).server_peer;
        for online in [
            "http://server.tail1.ts.net:8100",
            "http://SERVER.tail1.ts.net.:8100",
            "http://server:8100",
            "http://100.64.0.2:8100",
            "http://plain:8100",
            "http://me:8100",
            "http://100.64.0.1:8100",
        ] {
            assert_eq!(of(online), "online", "{online}");
        }
        assert_eq!(of("https://nas.tail1.ts.net"), "offline");
        assert_eq!(of("http://100.64.0.3:8100"), "offline");
        // The same short name on another tailnet, another host, no address
        for unknown in ["http://server.tail2.ts.net:8100", "http://other:8100", "", "x"] {
            assert_eq!(of(unknown), "unknown", "{unknown}");
        }
    }

    #[test]
    fn the_tailnet_and_its_problems() {
        let with = |state, tun, note: &str| {
            let t = TunnelStatus {
                state,
                tun,
                tun_note: note.into(),
                ..running()
            };
            let r = Reach::of(&t, "http://server:8100");
            (r.tailnet, r.problem, r.server_peer)
        };
        assert_eq!(with("running", "on", ""), ("running", "", "online"));
        // The elevated core set up before still carries the other applications
        assert_eq!(with("running", "outdated", ""), ("running", "", "online"));
        assert_eq!(with("running", "setup", ""), ("running", NEEDS_ADMIN, "online"));
        assert_eq!(
            with("running", "unavailable", "管理者権限がないため、他のアプリケーションは tailnet に接続できません"),
            ("running", NEEDS_ADMIN, "online")
        );
        assert_eq!(
            with("running", "unavailable", "他のアプリケーションは tailnet に接続できません"),
            ("running", NO_TAILNET, "online")
        );
        assert_eq!(with("login", "setup", ""), ("login", NEEDS_ADMIN, "unknown"));
        assert_eq!(with("approval", "on", ""), ("approval", "", "unknown"));
        assert_eq!(with("starting", "", ""), ("starting", "", "unknown"));
        assert_eq!(with("conflict", "off", ""), ("os", "", "unknown"));
        assert_eq!(with("missing", "off", ""), ("os", "", "unknown"));
        assert_eq!(with("off", "off", ""), ("off", "", "unknown"));
        // The core ended and waits to start again
        assert_eq!(with("error", "on", ""), ("starting", "", "unknown"));
    }
}
