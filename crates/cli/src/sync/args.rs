//! `3pino-works sync …`. A folder is named as in the list, or by its path of the share; the app settings are
//! `app-settings`. A value which the running Pinohub can list is optional here: left out, the list is shown (mod.rs).

use std::path::PathBuf;

use clap::{Args, Subcommand, ValueEnum};

use crate::args::{non_empty, non_empty_path};

#[derive(Debug, Args)]
pub struct SyncArgs {
    /// Print JSON.
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub action: Option<Action>,
}

#[derive(Debug, Subcommand)]
pub enum Action {
    /// List the folders (the same as `3pino-works sync` without a command).
    List,
    /// Show the status, settings and devices of a folder. All folders when omitted.
    Show(Folder),
    /// Start syncing a folder of this device.
    Add(AddArgs),
    /// Download a folder which another device syncs.
    Download(DownloadArgs),
    /// Start syncing the app settings.
    AppSettings(AppSettingsArgs),
    /// Sync now and wait until it ends. All folders when omitted.
    Now {
        #[arg(value_name = "FOLDER", value_parser = non_empty)]
        folder: Option<String>,
    },
    /// Pause syncing on this device.
    Pause(Folder),
    /// Resume syncing on this device.
    Resume(Folder),
    /// Stop syncing a folder. The files are kept.
    Remove {
        #[command(flatten)]
        folder: Folder,
        /// Remove it from all devices.
        #[arg(long)]
        all: bool,
        #[command(flatten)]
        confirm: Yes,
    },
    /// Show or set what happens on a conflict (for all devices).
    Policy {
        #[command(flatten)]
        folder: Folder,
        /// manual: choose by hand; latest: the newest content wins. Shown when omitted.
        policy: Option<Policy>,
    },
    /// Show a change which needs confirmation, and apply or undo it.
    Confirm {
        #[command(flatten)]
        folder: Folder,
        /// Shown when omitted.
        action: Option<ConfirmAction>,
        #[command(flatten)]
        confirm: Yes,
    },
    /// List the conflicts, or show one.
    Conflicts {
        #[command(flatten)]
        folder: Folder,
        /// A file or a conflict ID, as listed. Shows its content.
        #[arg(value_name = "FILE", value_parser = non_empty)]
        file: Option<String>,
    },
    /// Choose what a conflict keeps.
    Resolve {
        #[command(flatten)]
        folder: Folder,
        /// A file or a conflict ID, as `conflicts` lists them.
        #[arg(value_name = "FILE", value_parser = non_empty)]
        file: Option<String>,
        /// current: the current version; other: the other version; both: keep both.
        choice: Option<Keep>,
    },
    /// List the files which cannot sync.
    Problems(Folder),
    /// Show the history, the files of a change, or the difference of a file.
    History {
        #[command(flatten)]
        folder: Folder,
        /// The ID of a change, as `history` lists it.
        #[arg(value_name = "HISTORY_ID", value_parser = non_empty)]
        entry: Option<String>,
        /// A file of the change.
        #[arg(value_name = "FILE", value_parser = non_empty)]
        file: Option<String>,
        /// Show the changes before this one.
        #[arg(long, value_name = "ID", value_parser = non_empty, conflicts_with = "entry")]
        before: Option<String>,
    },
    /// Undo a change. With a file, only that file goes back to before the change.
    Undo {
        #[command(flatten)]
        folder: Folder,
        /// The ID of a change, as `history` lists it.
        #[arg(value_name = "HISTORY_ID", value_parser = non_empty)]
        entry: Option<String>,
        #[arg(value_name = "FILE", value_parser = non_empty)]
        file: Option<String>,
        #[command(flatten)]
        confirm: Yes,
    },
    /// Take a folder back to how it was right after a change.
    Rollback {
        #[command(flatten)]
        folder: Folder,
        /// The ID of a change, as `history` lists it.
        #[arg(value_name = "HISTORY_ID", value_parser = non_empty)]
        entry: Option<String>,
        #[command(flatten)]
        confirm: Yes,
    },
    /// List the files, or the versions of a file.
    Versions {
        #[command(flatten)]
        folder: Folder,
        #[arg(value_name = "FILE", value_parser = non_empty)]
        file: Option<String>,
        /// Show the versions before this one.
        #[arg(long, value_name = "ID", value_parser = non_empty)]
        before: Option<String>,
    },
    /// Restore an earlier version of a file.
    Restore {
        #[command(flatten)]
        folder: Folder,
        /// A file, as `versions` lists it.
        #[arg(value_name = "FILE", value_parser = non_empty)]
        file: Option<String>,
        /// The ID of a version, as `versions <FOLDER> <FILE>` lists it.
        #[arg(value_name = "VERSION_ID", value_parser = non_empty)]
        version: Option<String>,
    },
    /// Show or change what is excluded.
    Exclude {
        #[command(flatten)]
        folder: Folder,
        #[command(subcommand)]
        action: Option<ExcludeAction>,
    },
}

#[derive(Debug, Args)]
pub struct Folder {
    /// A name as listed, or a path of the share. app-settings for the app settings.
    #[arg(value_name = "FOLDER", value_parser = non_empty)]
    pub folder: Option<String>,
}

#[derive(Debug, Args)]
pub struct Yes {
    /// Run without asking.
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct Start {
    /// A pattern to exclude as well, written as on the screen.
    #[arg(long, value_name = "PATTERN", value_parser = non_empty, allow_hyphen_values = true)]
    pub exclude: Vec<String>,

    /// For files which differ: download takes the share's content, upload this device's.
    #[arg(long)]
    pub differ: Option<Side>,

    #[command(flatten)]
    pub confirm: Yes,
}

#[derive(Debug, Args)]
pub struct AddArgs {
    /// The folder on this device.
    #[arg(value_name = "PATH", value_parser = non_empty_path)]
    pub path: Option<PathBuf>,

    /// The path on the share. The folder's name when omitted.
    #[arg(long, value_name = "SHARE_PATH", value_parser = non_empty)]
    pub share: Option<String>,

    #[command(flatten)]
    pub start: Start,
}

#[derive(Debug, Args)]
pub struct DownloadArgs {
    #[command(flatten)]
    pub folder: Folder,

    /// Where to put it. In the documents folder when omitted.
    #[arg(value_name = "PATH", value_parser = non_empty_path)]
    pub path: Option<PathBuf>,

    #[command(flatten)]
    pub start: Start,
}

#[derive(Debug, Args)]
pub struct AppSettingsArgs {
    /// For files which differ: download takes the other devices' settings, upload this device's.
    #[arg(long)]
    pub differ: Option<Side>,

    #[command(flatten)]
    pub confirm: Yes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Side {
    Download,
    Upload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Policy {
    Manual,
    Latest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ConfirmAction {
    /// Apply the change.
    Apply,
    /// Undo the change.
    Undo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Keep {
    Current,
    Other,
    Both,
}

#[derive(Debug, Subcommand)]
pub enum ExcludeAction {
    /// Add patterns.
    Add {
        #[arg(value_name = "PATTERN", value_parser = non_empty)]
        lines: Vec<String>,
    },
    /// Remove lines.
    Remove {
        #[arg(value_name = "PATTERN", value_parser = non_empty)]
        lines: Vec<String>,
    },
    /// Replace the whole list with a file's content. - reads the input.
    Set {
        #[arg(value_name = "FILE", value_parser = non_empty)]
        file: Option<String>,
    },
    /// Go back to the default list.
    Reset,
}
