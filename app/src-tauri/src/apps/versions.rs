use super::{catalog, platform, SELF_ID};
use std::collections::BTreeMap;
use tokio::sync::watch;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Versions {
    pub os: String,
    /// Keyed by the catalog's ids.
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

/// None until the first reading.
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
