//! The sing-box config of the core on a PC. The same node as Android's (`ConfigBuilder.kt`, docs/tunnel.md), without
//! what a PC does not have: no AdGuard, no exit, no tun. A local SOCKS5/HTTP proxy (`mixed`) is the way in; what is
//! for the tailnet goes to the tailscale endpoint, the rest goes out directly. The `api` service on a local port lets
//! pinohub ask the core for the tailnet's state (`sing-box api tailscale status`).
//!
//! `core/desktop-sample.json` is this config for fixed inputs: the test below keeps it equal, and core.yml runs
//! `sing-box check` on it, so a change that the core would refuse is found in CI.

use serde_json::{json, Value};
use std::path::Path;

pub const TAG_IN: &str = "in";
pub const TAG_TS: &str = "ts";
pub const TAG_TS_DNS: &str = "ts-dns";
pub const TAG_DIRECT: &str = "direct";
pub const TAG_API: &str = "api";

const TAILNET_CIDRS: [&str; 2] = ["100.64.0.0/10", "fd7a:115c:a1e0::/48"];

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
        "inbounds": [
            { "type": "mixed", "tag": TAG_IN, "listen": "127.0.0.1", "listen_port": i.proxy_port },
        ],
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
            "rules": [
                // Connections that arrive from the tailnet (the endpoint rewrites the destination to 127.0.0.1)
                // reach the apps on this PC.
                { "inbound": [TAG_TS], "action": "route", "outbound": TAG_DIRECT },
                // Tailnet: the names and addresses the node claims (machines, subnets).
                { "preferred_by": [TAG_TS], "action": "resolve", "server": TAG_TS_DNS },
                { "preferred_by": [TAG_TS], "action": "route", "outbound": TAG_TS },
                { "ip_cidr": TAILNET_CIDRS, "action": "route", "outbound": TAG_TS },
                // The LAN and loopback stay local.
                { "ip_is_private": true, "action": "route", "outbound": TAG_DIRECT },
            ],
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
    full.trim_end_matches('-').chars().take(63).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    pub(super) fn sample() -> Value {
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
        })
    }

    #[test]
    fn the_sample_for_ci_is_this_config() {
        let file: Value =
            serde_json::from_str(include_str!("../../../../core/desktop-sample.json"))
                .expect("core/desktop-sample.json is JSON");
        assert_eq!(
            sample(),
            file,
            "core/desktop-sample.json differs; write the config of `sample()` there"
        );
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
    fn the_first_rule_sends_the_tailnet_s_connections_to_the_apps() {
        let rules = &sample()["route"]["rules"];
        assert_eq!(rules[0]["inbound"][0], TAG_TS);
        assert_eq!(rules[0]["outbound"], TAG_DIRECT);
    }

    #[test]
    fn the_default_name_is_a_dns_label() {
        assert_eq!(default_hostname("DESKTOP-ABC"), "pinohub-desktop-abc");
        assert_eq!(default_hostname("My PC (work)"), "pinohub-my-pc-work");
        assert_eq!(default_hostname(""), "pinohub");
        assert_eq!(default_hostname("日本語"), "pinohub");
        assert_eq!(default_hostname(&"a".repeat(100)).len(), 63);
    }
}
