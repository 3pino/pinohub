//! Pinohub Sync (development/sync.md): folders of this device kept the same as folders of the server's share. The
//! engine is `pinohub-sync-core`; `host` runs one for each folder. `pc` joins it to the app of a PC (the screen's
//! commands and event, the tray, notifications, the connection to the server and its pushes) and `cli` to
//! `3pino-works sync`, `android` to the core's process of an Android device.

#[cfg(any(windows, target_os = "linux"))]
mod cli;
mod detect;
#[cfg(any(windows, target_os = "linux"))]
mod english;
mod host;
mod news;
mod remote;
mod store;
mod tree;
mod view;

#[cfg(target_os = "android")]
pub(crate) mod android;
#[cfg(any(windows, target_os = "linux"))]
pub(crate) mod pc;

#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests;

#[cfg(any(windows, target_os = "linux"))]
pub(crate) use pc::{before_update, diagnose, pushed, shutdown, start};

use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;

use serde::Serialize;

use self::remote::lock;

/// A folder of this device: as it is given back to the commands, and as it is shown.
#[derive(Serialize)]
pub(crate) struct Place {
    root: String,
    shown: String,
}

/// The folders the picker returned in this run: the screen cannot name another one.
#[derive(Default)]
struct Picked(Mutex<HashSet<String>>);

impl Picked {
    fn keep(&self, root: &str) {
        lock(&self.0).insert(root.to_owned());
    }

    fn check(&self, root: &str) -> Result<(), String> {
        if lock(&self.0).contains(root) {
            Ok(())
        } else {
            Err("フォルダを選択してください".into())
        }
    }

    /// Keeps `root` as one which may be named, and says how it is shown.
    fn place(&self, root: String, home: Option<&Path>) -> Place {
        self.keep(&root);
        Place {
            shown: view::shown_root(Path::new(&root), home),
            root,
        }
    }
}
