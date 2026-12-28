//! Where a PC's pinohub keeps its files (development/data.md).
//!
//! The unified folder of the 3pino Works apps: `~/.3pino-works/pinohub/` (Windows `%USERPROFILE%\.3pino-works\pinohub\`;
//! `$THREEPINO_WORKS_HOME/pinohub/`). The versions before used `<config>/pinohub/`, `<cache>/pinohub/` and
//! `<local data>/pinohub/`: their settings and the tailnet's state are copied once (`migrate.rs`) and are not removed.
//! When that does not work, the old folders stay in use for this run.
//!
//! `PINOHUB_CONFIG_DIR` (an absolute path) replaces both settings folders, as in the other apps' reader
//! (`tauri-plugin-pinohub`).

mod migrate;
pub(crate) mod store;
pub(crate) mod watch;

use std::path::{Path, PathBuf};
use std::sync::RwLock;
use tauri_kit::app_paths::{self, AppPaths, WorksHome};

const APP_ID: &str = "pinohub";
/// `identifier` of tauri.conf.json: the old window state is in its folder.
const IDENTIFIER: &str = "dev.pinohub.app";
const OVERRIDE_ENV: &str = "PINOHUB_CONFIG_DIR";

/// The folders of this PC: the old ones and the unified one.
#[derive(Debug, Clone)]
pub(crate) struct Roots {
    /// The unified app folder; `None` when it cannot be resolved.
    pub unified: Option<PathBuf>,
    /// The old settings folder, `<config>/pinohub` (`config.json`, `tunnel/`).
    pub config: PathBuf,
    /// The old cache folder (`downloads/`).
    pub cache: PathBuf,
    /// The old local data folder (`display/`).
    pub local_data: PathBuf,
}

impl Roots {
    fn from_env() -> Option<Self> {
        let replaced = std::env::var_os(OVERRIDE_ENV).map(PathBuf::from);
        if replaced.as_ref().is_some_and(|dir| !dir.is_absolute()) {
            return None;
        }
        let config = match &replaced {
            Some(dir) => dir.clone(),
            None => dirs::config_dir()?.join(APP_ID),
        };
        let unified =
            replaced.or_else(
                || match WorksHome::resolve().and_then(|home| home.app(APP_ID)) {
                    Ok(app) => Some(app.root().to_path_buf()),
                    Err(e) => {
                        eprintln!("pinohub: no unified data folder ({e})");
                        None
                    }
                },
            );
        Some(Self {
            unified,
            cache: dirs::cache_dir().map_or_else(|| config.join("cache"), |d| d.join(APP_ID)),
            local_data: dirs::data_local_dir().map_or_else(|| config.clone(), |d| d.join(APP_ID)),
            config,
        })
    }

    /// The paths in the unified folder, whether it is in use or not.
    fn unified_paths(&self) -> Option<AppPaths> {
        AppPaths::from_root(self.unified.as_ref()?).ok()
    }
}

/// Which folders are in use.
#[derive(Debug, Clone)]
pub(crate) struct Layout {
    pub roots: Roots,
    /// The unified folder, when it is in use; `None`: the old folders are.
    unified: Option<AppPaths>,
    /// Why the old folders are in use.
    fallback: Option<String>,
}

impl Layout {
    fn in_unified(roots: Roots, app: AppPaths) -> Self {
        Self {
            roots,
            unified: Some(app),
            fallback: None,
        }
    }

    fn in_old(roots: Roots, why: impl Into<String>) -> Self {
        Self {
            roots,
            unified: None,
            fallback: Some(why.into()),
        }
    }

    pub fn unified(&self) -> Option<&AppPaths> {
        self.unified.as_ref()
    }

    /// One line for the report.
    pub fn describe(&self) -> String {
        match &self.unified {
            Some(app) => app.root().display().to_string(),
            None => format!(
                "{} (the old folders: {})",
                self.roots.config.display(),
                self.fallback.as_deref().unwrap_or("not moved")
            ),
        }
    }

    /// Where the diagnostic log is written (`app.log`, `crash.log`): the unified folder's `logs/`, also while the old
    /// folders are in use and that folder can be made; else beside the old settings.
    pub fn diag_logs_dir(&self) -> PathBuf {
        if let Some(app) = &self.unified {
            return app.logs_dir();
        }
        match self.roots.unified_paths().map(|app| app.logs_dir()) {
            Some(dir) if app_paths::fs::ensure_dir(&dir).is_ok() => dir,
            _ => self.roots.config.join("logs"),
        }
    }

    /// Pinohub Sync's folders and their state (`local/sync/`). In the unified folder also while the old ones are in
    /// use, when it can be made, so that the same folders are found in every run.
    pub fn sync_dir(&self) -> PathBuf {
        if let Some(app) = &self.unified {
            return app.local_dir().join("sync");
        }
        match self.roots.unified_paths().map(|app| app.local_dir()) {
            Some(local) if app_paths::fs::ensure_dir(&local).is_ok() => local.join("sync"),
            _ => self.roots.config.join("sync"),
        }
    }

    /// Where the apps' installers are downloaded to.
    pub fn downloads_dir(&self) -> PathBuf {
        match &self.unified {
            Some(app) => app.cache_dir().join("downloads"),
            None => self.roots.cache.join("downloads"),
        }
    }

    /// adb and ffmpeg of the extra screen.
    pub fn display_tools_dir(&self) -> PathBuf {
        match &self.unified {
            Some(app) => app.tools_dir().join("display"),
            None => self.roots.local_data.join("display"),
        }
    }

    pub fn display_log(&self) -> PathBuf {
        match &self.unified {
            Some(app) => app.logs_dir().join("display.log"),
            None => self.display_tools_dir().join("display.log"),
        }
    }

    /// The last measurement of the extra screen's delay.
    pub fn display_measure_log(&self) -> PathBuf {
        self.display_log().with_file_name("display-measure.log")
    }

    /// Why the last use of the extra screen ended in an error.
    #[cfg(any(windows, target_os = "linux", test))]
    pub fn display_last_error(&self) -> PathBuf {
        match &self.unified {
            Some(app) => app.logs_dir().join("display-last-error.txt"),
            None => self.display_tools_dir().join("last-error.txt"),
        }
    }
}

/// Moves what Pinohub manages into `app/` of the unified folder ([`app_paths::layout::move_into_app`]), when no
/// other process uses it. For the start, before [`hold`] and before any path of the folder is kept. What cannot be
/// moved is used where it is, and a later start tries again: then this returns a line for the diagnostic log.
pub(crate) fn move_into_app() -> Option<String> {
    let app = Roots::from_env()?.unified_paths()?;
    let stop = || {
        app_paths::layout::alone()?;
        // What a run left behind when it ended without stopping it keeps files of the folder open
        crate::tunnel::stop_left_core(&app.local_dir().join("core.pid")).map_err(std::io::Error::other)?;
        crate::display::kill_left_adb(&app.tools_dir());
        Ok(())
    };
    match app_paths::layout::move_into_app(&app, &[], stop) {
        Ok(done) if done.left.is_empty() => None,
        Ok(done) => Some(format!("not moved into app/: {:?}", done.left)),
        Err(e) => Some(format!("not moved into app/: {e}")),
    }
}

/// Marks that this process uses the unified folder ([`app_paths::layout::hold`]). For the start, before any path
/// of the folder is kept; keep the result while the app runs.
pub(crate) fn hold() -> Option<app_paths::layout::InUse> {
    let app = Roots::from_env()?.unified_paths()?;
    app_paths::layout::hold(&app)
        .map_err(|e| eprintln!("pinohub: cannot mark the data folder in use ({e})"))
        .ok()
}

static CURRENT: RwLock<Option<Layout>> = RwLock::new(None);

/// Moves the old data (once) and settles which folders this run uses. For the app's start, after the single-instance
/// check: no other pinohub writes the old files then.
pub(crate) fn init() -> Option<Layout> {
    let layout = Roots::from_env().map(migrate::run);
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = layout.clone();
    layout
}

/// The folders in use. Before [`init`] (tests): as they are now, without writing anything.
pub(crate) fn layout() -> Option<Layout> {
    if let Some(layout) = CURRENT.read().unwrap_or_else(|e| e.into_inner()).clone() {
        return Some(layout);
    }
    Roots::from_env().map(migrate::look)
}

/// A PC whose folders are all under `dir`, started once (for the tests of other modules).
#[cfg(test)]
pub(crate) fn layout_under(dir: &Path) -> Layout {
    migrate::run(Roots {
        unified: Some(dir.join("works").join(APP_ID)),
        config: dir.join("config"),
        cache: dir.join("cache"),
        local_data: dir.join("local-data"),
    })
}

/// See [`Layout::diag_logs_dir`]; `None` when there is no folder at all.
pub(crate) fn diag_logs_dir() -> Option<PathBuf> {
    layout().map(|layout| layout.diag_logs_dir())
}

/// Where the window's place is kept: `<app>/local/window-state.json`. The window-state plugin reads it as it starts,
/// so this runs while the app is built (it only makes a file that is not there, which is harmless when another pinohub
/// runs). `None`: the plugin keeps its own place, the old one.
pub(crate) fn window_state_path() -> Option<String> {
    let app = AppPaths::from_root(Roots::from_env()?.unified?).ok()?;
    let old = dirs::config_dir()?
        .join(IDENTIFIER)
        .join(".window-state.json");
    take_window_state(&app.window_state_json(), &old)
}

fn take_window_state(new: &Path, old: &Path) -> Option<String> {
    // The plugin does not make the folder of its file
    if let Some(folder) = new.parent() {
        if let Err(e) = app_paths::fs::ensure_dir(folder) {
            eprintln!("pinohub: cannot keep the window's place in the new folder ({e})");
            return None;
        }
    }
    if !new.exists() {
        if let Ok(bytes) = std::fs::read(old) {
            if let Err(e) = app_paths::fs::atomic_write_if_unchanged(new, None, &bytes) {
                eprintln!("pinohub: cannot take over the window's place ({e})");
            }
        }
    }
    let path = if new.exists() || !old.exists() {
        new
    } else {
        old
    };
    path.to_str().map(str::to_owned)
}

#[cfg(test)]
mod tests;
