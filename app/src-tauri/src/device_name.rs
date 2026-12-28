//! This PC's name: its name on the tailnet (the MagicDNS short name, `kaz-win10`), the one name of a device in
//! Pinohub and the 3pino Works apps (development/tunnel.md, "デバイスの名前"). The core says it, or the OS's
//! Tailscale while that carries the PC. What was said last is kept in `local/device.json`, for when the tailnet is
//! not up. A name is only shown, and matched by the conditions of an exclude list: a device is told from another
//! by its ID.

use crate::data::store;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tauri_kit::session_end;
use tokio::sync::watch;

/// How often the OS's Tailscale is asked again: the user may rename the device.
const ASK_OS_EVERY: Duration = Duration::from_secs(60);

fn changed() -> &'static watch::Sender<()> {
    static CHANGED: OnceLock<watch::Sender<()>> = OnceLock::new();
    CHANGED.get_or_init(|| watch::channel(()).0)
}

/// The name on the tailnet; None: this PC has not been on one yet.
pub(crate) fn tailnet() -> Option<String> {
    store::tailnet_name().map(|name| plain(&name).to_owned())
}

/// Without the `pinohub-` which the core joins the tailnet under (`default_hostname`): the same name as while the
/// OS's Tailscale carries the PC.
fn plain(name: &str) -> &str {
    name.strip_prefix("pinohub-")
        .filter(|rest| !rest.is_empty())
        .unwrap_or(name)
}

/// What is shown and sent: the name on the tailnet, or the OS's name while there is none.
pub(crate) fn shown() -> String {
    tailnet().unwrap_or_else(os_name)
}

/// The OS's name of this PC (its host name): the name asked for on the tailnet comes from it.
pub(crate) fn os_name() -> String {
    #[cfg(target_os = "linux")]
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    #[cfg(windows)]
    let name = std::env::var("COMPUTERNAME").unwrap_or_default();
    let name = name.trim();
    if name.is_empty() {
        "PC".into()
    } else {
        name.chars().take(100).collect()
    }
}

/// The first label of a full name on the tailnet (`kaz-win10.tail1234.ts.net.`), [`plain`]; None: not a name.
fn short(dns: &str) -> Option<&str> {
    if dns.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    let label = dns.split('.').next().filter(|label| !label.is_empty());
    label.map(plain)
}

/// This PC's full name on the tailnet was said (every time the state is read: most often the same one).
pub(crate) fn seen(dns: &str) {
    static KEPT: Mutex<Option<String>> = Mutex::new(None);
    let Some(name) = short(dns) else {
        return;
    };
    let Ok(mut kept) = KEPT.lock() else {
        return;
    };
    if kept.as_deref() == Some(name) {
        return;
    }
    // as it is kept, which may still have the prefix
    if store::tailnet_name().as_deref() != Some(name) {
        if let Err(e) = store::set_tailnet_name(name) {
            crate::diag::warn_change("tunnel", &format!("cannot keep the device's name: {e}"));
            return;
        }
        changed().send_replace(());
    }
    *kept = Some(name.to_owned());
}

/// Changes of the name from now on.
pub(crate) fn changes() -> watch::Receiver<()> {
    changed().subscribe()
}

/// While the core of Pinohub does not carry this PC (the OS's Tailscale may), the name is asked of the OS's
/// Tailscale: at once, then now and then. Does not return.
pub(crate) async fn follow_os_tailscale() {
    loop {
        if let Ok(Some(dns)) = tauri::async_runtime::spawn_blocking(ask_os_tailscale).await {
            seen(&dns);
        }
        tokio::time::sleep(ASK_OS_EVERY).await;
    }
}

fn ask_os_tailscale() -> Option<String> {
    // The tests' stand-in for the OS's Tailscale has no command to ask
    if std::env::var_os("PINOHUB_OS_TAILSCALE").is_some() {
        return None;
    }
    let mut command = Command::new("tailscale");
    command
        .args(["status", "--json"])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(crate::display::CREATE_NO_WINDOW);
    }
    name_in_status(&session_end::output(&mut command).ok()?.stdout)
}

/// This device's full name in what `tailscale status --json` says, while it is connected.
fn name_in_status(json: &[u8]) -> Option<String> {
    let status: serde_json::Value = serde_json::from_slice(json).ok()?;
    if status["BackendState"] != "Running" {
        return None;
    }
    status["Self"]["DNSName"].as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_short_name_is_the_first_label() {
        assert_eq!(short("kaz-win10.tail1234.ts.net."), Some("kaz-win10"));
        assert_eq!(short("pixel.tail1234.ts.net"), Some("pixel"));
        assert_eq!(short("pinohub-kaz-win10.tail1234.ts.net"), Some("kaz-win10"));
        assert_eq!(short("pinohub.tail1234.ts.net"), Some("pinohub"));
        assert_eq!(short(""), None);
        assert_eq!(short("100.64.0.1"), None);
    }

    #[test]
    fn the_os_tailscale_says_the_name_while_connected() {
        let status = br#"{"BackendState":"Running","Self":{"DNSName":"main.tail1.ts.net."}}"#;
        assert_eq!(
            name_in_status(status).as_deref(),
            Some("main.tail1.ts.net.")
        );
        let stopped = br#"{"BackendState":"Stopped","Self":{"DNSName":"main.tail1.ts.net."}}"#;
        assert_eq!(name_in_status(stopped), None);
    }
}
