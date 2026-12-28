//! The device side of Pinohub Sync: keeps one local folder the same as a folder of the server.
//!
//! Each cycle ([`Engine::sync_once`]) compares three states of every path: what both sides last had
//! in common, this device's files, and the server's. It never removes content which it has not
//! verified to be on the server or kept on the device, and stops when in doubt. The design is in
//! `development/sync.md`.
//!
//! The engine has no notion of time: the host decides when to synchronise, with [`Runner`] or by
//! itself. It does not depend on Tauri.

mod app_settings;
mod apply;
mod db;
mod engine;
mod fsutil;
#[cfg(feature = "http")]
mod http;
mod marker;
mod plan;
mod remote;
mod runner;
mod scan;
#[cfg(feature = "test-support")]
pub mod testing;
mod transfer;

pub use app_settings::{outdated_apps, Apps};
pub use engine::{
    check_new_root, preview, preview_listed, AddError, AffectedPath, Direction, Engine,
    EngineConfig, EngineError, Gate, Hold, Interrupt, JoinChoice, MassChange, Preview, Status,
    SyncReport,
};
#[cfg(feature = "http")]
pub use http::HttpRemote;
pub use pinohub_sync_protocol as protocol;
pub use remote::{JournalPart, Remote, RemoteError};
pub use runner::{Runner, Triggers};
pub use scan::{Problem, ProblemKind};

/// A point the engine passes. Tests use it to change files or to stop the process there.
#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub enum Step<'a> {
    Pulled,
    Scanned,
    Uploading(&'a str),
    Committing,
    /// The server has applied the operations; the device has not recorded the results yet.
    Committed,
    Downloading(&'a str),
    Downloaded(&'a str),
    Replacing(&'a str),
    MovedAside(&'a str),
    Installed(&'a str),
    Removing(&'a str),
    SettingAside(&'a str),
    MadeDir(&'a str),
    /// A name is about to change its case.
    Renaming(&'a str),
    Recording(&'a str),
    /// The server has answered for a journal, and this device's file has not been appended to yet.
    Journal(&'a str),
    /// Content was taken away from a path (it went to the trash).
    Removed {
        path: &'a str,
        hash: &'a str,
    },
}

#[doc(hidden)]
pub type Observer = std::sync::Arc<dyn Fn(Step<'_>) + Send + Sync>;
