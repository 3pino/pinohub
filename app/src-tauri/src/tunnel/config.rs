//! The sing-box config of the core on a PC. The same node as Android's (`ConfigBuilder.kt`, development/tunnel.md), without
//! what a PC does not have: no AdGuard, no exit. A local SOCKS5/HTTP proxy (`mixed`) is the way in; what is for the
//! tailnet goes to the tailscale endpoint, the rest goes out directly. The `api` service on a local port lets
//! pinohub ask the core for the tailnet's state (`sing-box api tailscale status`).
//!
//! With `tun` (always, unless there is no privilege for it), the tailnet's addresses (only those: the rest of the network is not touched) are routed into a tun
//! device too, so any program of the OS (ssh, SMB, a browser) reaches the tailnet without the proxy. Making the
//! device needs a privilege (Linux: CAP_NET_ADMIN on the core; Windows: the elevated task, `elevated.rs`).
//!
//! `core/desktop-sample.json` and `core/desktop-sample-tun.json` are this config for fixed inputs: the tests below
//! keep them equal, and core.yml runs `sing-box check` on them, so a change that the core would refuse is found
//! in CI.

use serde_json::{json, Value};
use std::path::Path;

pub const TAG_IN: &str = "in";
pub const TAG_TS: &str = "ts";
pub const TAG_TS_DNS: &str = "ts-dns";
pub const TAG_DIRECT: &str = "direct";
pub const TAG_API: &str = "api";
pub const TAG_TUN: &str = "tun";

/// The tun device's own addresses (nothing is routed to them but the DNS queries the OS may send there). Not
/// 172.16/12, which Docker's networks use.
const TUN_ADDRESSES: [&str; 2] = ["198.19.0.1/30", "fdfe:dcba:9876::1/126"];
pub const TUN_NAME: &str = "pinohub";

const TAILNET_CIDRS: [&str; 2] = ["100.64.0.0/10", "fd7a:115c:a1e0::/48"];
/// The device's own subnets: routed into it so the OS's DNS queries to its address arrive.
const TUN_SUBNETS: [&str; 2] = ["198.19.0.0/30", "fdfe:dcba:9876::/126"];

/// What the config is made from.
pub struct Input<'a> {
    pub log: &'a Path,
    pub state_dir: &'a Path,
    pub hostname: &'a str,
    pub auth_key: &'a str,
    pub control_url: &'a str,
    pub proxy_port: u16,
    pub api_port: u16,
    pub api_secret: &'a str,
    /// Route the tailnet's addresses into a tun device as well.
    pub tun: bool,
}

pub fn build(i: &Input) -> Value {
    let mut ts = json!({
        "type": "tailscale",
        "tag": TAG_TS,
        "state_directory": i.state_dir.to_string_lossy(),
        "hostname": i.hostname,
        "disable_taildrop": true,
        // The option is the patch's (core/patches/sing-box-lx). A PC is on a steady network: the stock behaviour.
        "neptuel_power_mode": "stock",
    });
    if !i.auth_key.is_empty() {
        ts["auth_key"] = json!(i.auth_key);
    }
    if !i.control_url.is_empty() {
        ts["control_url"] = json!(i.control_url);
    }
    let mut inbounds = vec![
        json!({ "type": "mixed", "tag": TAG_IN, "listen": "127.0.0.1", "listen_port": i.proxy_port }),
    ];
    let mut rules = if i.tun {
        // The endpoint maps incoming connections to loopback. Keep Pinohub's private proxy and API
        // local, but leave application ports to the tailnet's access rules.
        vec![
            json!({ "inbound": [TAG_TS], "port": [i.proxy_port, i.api_port], "action": "reject" }),
            json!({ "inbound": [TAG_TS], "action": "route", "outbound": TAG_DIRECT }),
        ]
    } else {
        vec![json!({ "inbound": [TAG_TS], "action": "reject" })]
    };
    if i.tun {
        inbounds.push(json!({
            "type": "tun",
            "tag": TAG_TUN,
            "interface_name": TUN_NAME,
            "address": TUN_ADDRESSES,
            "auto_route": true,
            // Only the tailnet: the internet keeps the OS's route.
            "route_address": TAILNET_CIDRS.iter().chain(TUN_SUBNETS.iter()).collect::<Vec<_>>(),
            // As on Android: the stack answers inside the core, with no socket of its own.
            "stack": "gvisor",
        }));
        // A DNS query the OS sends to the device's address is answered by the core (the rules of `dns`)
        rules.push(json!({ "inbound": [TAG_TUN], "action": "sniff" }));
        rules.push(json!({ "inbound": [TAG_TUN], "protocol": "dns", "action": "hijack-dns" }));
    }
    rules.extend([
        // Tailnet: the names and addresses the node claims (machines, subnets).
        json!({ "preferred_by": [TAG_TS], "action": "resolve", "server": TAG_TS_DNS }),
        json!({ "preferred_by": [TAG_TS], "action": "route", "outbound": TAG_TS }),
        json!({ "ip_cidr": TAILNET_CIDRS, "action": "route", "outbound": TAG_TS }),
        // The LAN and loopback stay local.
        json!({ "ip_is_private": true, "action": "route", "outbound": TAG_DIRECT }),
    ]);
    json!({
        "log": { "level": "info", "timestamp": true, "output": i.log.to_string_lossy() },
        "dns": {
            "servers": [
                { "type": "local", "tag": "local" },
                { "type": "tailscale", "tag": TAG_TS_DNS, "endpoint": TAG_TS },
            ],
            "rules": [
                { "preferred_by": [TAG_TS_DNS], "server": TAG_TS_DNS },
            ],
            "final": "local",
        },
        "inbounds": inbounds,
        "endpoints": [ts],
        "outbounds": [
            { "type": "direct", "tag": TAG_DIRECT },
        ],
        "services": [
            {
                "type": "api",
                "tag": TAG_API,
                "listen": "127.0.0.1",
                "listen_port": i.api_port,
                "secret": i.api_secret,
                "dashboard": false,
            },
        ],
        "route": {
            "rules": rules,
            "final": TAG_DIRECT,
            "auto_detect_interface": true,
            "default_domain_resolver": "local",
        },
    })
}

/// The node's name on the tailnet when none is chosen: `pinohub-` and the PC's name (a DNS label).
pub fn default_hostname(device: &str) -> String {
    let mut name = String::new();
    for c in device.to_lowercase().chars() {
        let c = if c.is_ascii_alphanumeric() { c } else { '-' };
        if c == '-' && (name.is_empty() || name.ends_with('-')) {
            continue;
        }
        name.push(c);
    }
    let full = format!("pinohub-{}", name.trim_end_matches('-'));
    // `full` is ASCII; trim after truncating so a long name does not end in a hyphen.
    full[..full.len().min(63)].trim_end_matches('-').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    pub(super) fn sample(tun: bool) -> Value {
        let log = PathBuf::from("/tmp/pinohub-sample/core.log");
        let state = PathBuf::from("/tmp/pinohub-sample/tailscale");
        build(&Input {
            log: &log,
            state_dir: &state,
            hostname: "pinohub-sample",
            auth_key: "",
            control_url: "",
            proxy_port: 18081,
            api_port: 18082,
            api_secret: "sample-secret",
            tun,
        })
    }

    /// `UPDATE_SAMPLES=1 cargo test the_samples` writes the files (and the test then passes).
    #[test]
    fn the_samples_for_ci_are_this_config() {
        let files = [
            (
                false,
                "desktop-sample.json",
                include_str!("../../../../core/desktop-sample.json"),
            ),
            (
                true,
                "desktop-sample-tun.json",
                include_str!("../../../../core/desktop-sample-tun.json"),
            ),
        ];
        for (tun, name, text) in files {
            let want = sample(tun);
            if std::env::var_os("UPDATE_SAMPLES").is_some() {
                let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../core")
                    .join(name);
                let body = serde_json::to_string_pretty(&want).unwrap() + "\n";
                std::fs::write(path, body).unwrap();
                continue;
            }
            let file: Value =
                serde_json::from_str(text).unwrap_or_else(|_| panic!("core/{name} is JSON"));
            assert_eq!(
                want, file,
                "core/{name} differs; UPDATE_SAMPLES=1 cargo test the_samples"
            );
        }
    }

    #[test]
    fn the_tun_takes_only_the_tailnet_and_answers_its_dns() {
        let plain = sample(false);
        assert_eq!(plain["inbounds"].as_array().unwrap().len(), 1);
        let c = sample(true);
        let tun = &c["inbounds"][1];
        assert_eq!(tun["type"], "tun");
        let routes = tun["route_address"].as_array().unwrap();
        // No default route: the internet is the OS's
        assert!(routes.iter().all(|r| r != "0.0.0.0/0" && r != "::/0"));
        assert!(routes.iter().any(|r| r == "100.64.0.0/10"));
        let rules = c["route"]["rules"].as_array().unwrap();
        let hijack = rules
            .iter()
            .position(|r| r["action"] == "hijack-dns")
            .unwrap();
        let tailnet = rules.iter().position(|r| r["ip_cidr"].is_array()).unwrap();
        assert!(hijack < tailnet);
    }

    #[test]
    fn an_auth_key_and_a_control_server_are_passed_on_only_when_set() {
        let log = PathBuf::from("log");
        let state = PathBuf::from("state");
        let mut i = Input {
            log: &log,
            state_dir: &state,
            hostname: "h",
            auth_key: "",
            control_url: "",
            proxy_port: 1,
            api_port: 2,
            api_secret: "s",
            tun: false,
        };
        let plain = build(&i);
        assert!(plain["endpoints"][0].get("auth_key").is_none());
        assert!(plain["endpoints"][0].get("control_url").is_none());
        i.auth_key = "tskey-x";
        i.control_url = "https://hs.example";
        let keyed = build(&i);
        assert_eq!(keyed["endpoints"][0]["auth_key"], "tskey-x");
        assert_eq!(keyed["endpoints"][0]["control_url"], "https://hs.example");
    }

    #[test]
    fn tun_forwards_application_ports_but_not_pinohubs_private_ports() {
        let proxy = sample(false);
        let tun = sample(true);
        assert_eq!(
            proxy["route"]["rules"][0],
            json!({ "inbound": [TAG_TS], "action": "reject" })
        );
        let rules = &tun["route"]["rules"];
        assert_eq!(
            rules[0],
            json!({
                "inbound": [TAG_TS],
                "port": [tun["inbounds"][0]["listen_port"], tun["services"][0]["listen_port"]],
                "action": "reject"
            })
        );
        assert_eq!(
            rules[1],
            json!({ "inbound": [TAG_TS], "action": "route", "outbound": TAG_DIRECT })
        );
    }

    #[test]
    fn the_default_name_is_a_dns_label() {
        assert_eq!(default_hostname("DESKTOP-ABC"), "pinohub-desktop-abc");
        assert_eq!(default_hostname("My PC (work)"), "pinohub-my-pc-work");
        assert_eq!(default_hostname(""), "pinohub");
        assert_eq!(default_hostname("日本語"), "pinohub");
        assert_eq!(default_hostname(&"a".repeat(100)).len(), 63);
        assert_eq!(
            default_hostname(&format!("{}-b", "a".repeat(54))),
            format!("pinohub-{}", "a".repeat(54))
        );
    }
}
