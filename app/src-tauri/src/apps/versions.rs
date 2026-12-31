//! The OS's version and the installed apps of 3pino Works with theirs, as the server is told (server/link.rs): read at
//! the start, and again whenever the OS's list of installed programs changes.

use super::{catalog, platform, SELF_ID};
use std::collections::BTreeMap;
use tokio::sync::watch;

/// What the server is told of this PC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Versions {
    /// The OS's name and version.
    pub os: String,
    /// The installed apps (the catalog's ids) and their versions.
    pub apps: BTreeMap<String, String>,
}

fn read() -> Versions {
    let apps = catalog::ENTRIES
        .iter()
        .filter_map(|entry| {
            // Pinohub's own is the version that runs (an installed one may still wait for its restart)
            let version = if entry.id == SELF_ID {
                env!("CARGO_PKG_VERSION").to_owned()
            } else {
                // dpkg may write `~` for `-`
                platform::installed(entry)?.version.replace('~', "-")
            };
            Some((entry.id.to_owned(), version))
        })
        .collect();
    Versions {
        os: crate::diag::os_version(),
        apps,
    }
}

/// The versions as they are now and whenever they change; None until the first reading.
pub fn watch() -> watch::Receiver<Option<Versions>> {
    let (tx, rx) = watch::channel(None);
    tauri::async_runtime::spawn(async move {
        let (signal, mut changes) = watch::channel(());
        // Watching starts before the first reading: nothing is missed in between
        let _watch = platform::watch_installs(signal);
        loop {
            if let Ok(now) = tauri::async_runtime::spawn_blocking(read).await {
                tx.send_if_modified(|versions| {
                    let changed = versions.as_ref() != Some(&now);
                    if changed {
                        *versions = Some(now);
                    }
                    changed
                });
            }
            if changes.changed().await.is_err() {
                break;
            }
        }
        // The OS cannot be watched: what was read at the start stays
        std::future::pending::<()>().await;
    });
    rx
}
