use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use pinohub_sync_protocol::exclude::Excludes;
use pinohub_sync_protocol::path::MARKER_DIR;
use pinohub_sync_protocol::FolderSettings;

use crate::{Engine, EngineError, Hold, Interrupt, Status, SyncReport};

/// The default: never.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Triggers {
    pub interval: Option<Duration>,
    /// When files of the folder change, after they have been still for this long.
    pub watch: Option<Duration>,
}

/// A change which never becomes still is synchronised after this long.
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// The longest wait before what a cycle left over is tried again.
const LONGEST_RETRY: Duration = Duration::from_secs(300);

/// What stays left over (a file another program holds open) is tried ever less often.
fn retry_delay(still: Duration, retries: u32) -> Duration {
    still
        .saturating_mul(1 << retries.min(16))
        .min(LONGEST_RETRY.max(still))
}

type Task = Box<dyn FnOnce(&mut Engine) + Send>;

enum Command {
    SyncNow,
    Triggers(Triggers),
    Run(Task),
    /// As `Run`, for which the running cycle was asked to end.
    Urgent(Task),
    Changed,
    Stop,
}

pub struct Runner {
    commands: Sender<Command>,
    thread: Option<JoinHandle<Engine>>,
    watch_failed: Arc<AtomicBool>,
    interrupt: Interrupt,
}

fn matters(root: &Path, excludes: &Excludes, app_settings: bool, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return true;
    };
    if rel.starts_with(MARKER_DIR) {
        return false;
    }
    let parts: Option<Vec<&str>> = rel.iter().map(|part| part.to_str()).collect();
    let Some(parts) = parts.filter(|parts| !parts.is_empty()) else {
        return true;
    };
    let path = parts.join("/");
    if !app_settings {
        return !excludes.is_excluded(&path, false);
    }
    // An app which records a migration may have become ready to be synchronised. Its logs and caches, which
    // change all the time, must not keep the folder from ever being still.
    matches!(
        parts[..],
        [_, "local", "migration-state.json"] | [_, "app", "local", "migration-state.json"]
    ) || !excludes.is_excluded(&path, false)
        || !excludes.is_excluded(&path, true)
}

/// `listed`: what the folder left out in the last cycle. A line may have been taken out of the defaults there: what it
/// named counts then.
fn watcher(
    root: PathBuf,
    app_settings: bool,
    listed: Arc<Mutex<Option<Excludes>>>,
    commands: Sender<Command>,
) -> notify::Result<RecommendedWatcher> {
    let base = root.clone();
    let excludes = if app_settings {
        Excludes::app_settings::<&str>(&[])
    } else {
        Excludes::of(&FolderSettings::default())
            .map_err(|e| notify::Error::generic(&e.to_string()))?
    };
    let handle = move |event: notify::Result<notify::Event>| {
        // Reading is not a change; the engine's own temporary files are not either.
        let changed = match event {
            Ok(event) => {
                !matches!(event.kind, EventKind::Access(_))
                    && (event.paths.is_empty() || {
                        let listed = listed.lock().unwrap_or_else(PoisonError::into_inner);
                        let listed = listed.as_ref().filter(|_| !app_settings);
                        event.paths.iter().any(|p| {
                            matters(&base, &excludes, app_settings, p)
                                || listed.is_some_and(|listed| matters(&base, listed, false, p))
                        })
                    })
            }
            // events were lost: look at everything
            Err(_) => true,
        };
        if changed {
            let _ = commands.send(Command::Changed);
        }
    };
    // Links are not followed, as the scan does not: what one leads to is not in the folder.
    let config = Config::default().with_follow_symlinks(false);
    let mut watcher = RecommendedWatcher::new(handle, config)?;
    watcher.watch(&root, RecursiveMode::Recursive)?;
    Ok(watcher)
}

struct State {
    engine: Engine,
    commands: Sender<Command>,
    triggers: Triggers,
    watching: Option<RecommendedWatcher>,
    watch_failed: Arc<AtomicBool>,
    /// When the next cycle is due because of a change or a request.
    due: Option<Instant>,
    changed_since: Option<Instant>,
    every: Option<Instant>,
    /// The cycles in a row which left something over.
    retries: u32,
    /// The last cycle was ended early, and what it left has not been looked at since.
    cut: bool,
}

impl State {
    fn set(&mut self, triggers: Triggers) {
        self.triggers = triggers;
        self.every = triggers.interval.map(|i| Instant::now() + i);
        self.watching = None;
        self.watch();
    }

    /// Watches the folder if asked to and not watching. Without a watcher (too many folders, the
    /// folder away) the interval remains, and it is tried again before each cycle.
    fn watch(&mut self) {
        // nothing of a storage which is being taken out is opened
        if self.engine.config().gate.held() == Some(Hold::Absent) {
            self.watching = None;
        } else if self.triggers.watch.is_some() && self.watching.is_none() {
            let config = self.engine.config();
            let (root, app_settings) = (config.root.clone(), config.app_settings);
            let listed = self.engine.listed();
            self.watching = watcher(root, app_settings, listed, self.commands.clone()).ok();
        }
        let failed = self.triggers.watch.is_some() && self.watching.is_none();
        self.watch_failed.store(failed, Ordering::Relaxed);
    }

    fn changed(&mut self) {
        let Some(still) = self.triggers.watch else {
            return;
        };
        let now = Instant::now();
        let since = *self.changed_since.get_or_insert(now);
        self.due = Some((now + still).min(since + LONGEST_WAIT));
    }

    fn run(
        mut self,
        commands: Receiver<Command>,
        report: impl Fn(Result<SyncReport, EngineError>),
    ) -> Engine {
        loop {
            let next = [self.due, self.every].into_iter().flatten().min();
            let received = match next {
                Some(at) => commands.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match received {
                Ok(Command::SyncNow) => {
                    // The folder of a drive which was taken out and put back is another one, which
                    // the watcher does not see and does not say: an asked cycle watches anew.
                    self.watching = None;
                    self.due = Some(Instant::now());
                }
                Ok(Command::Triggers(triggers)) => self.set(triggers),
                Ok(Command::Run(task)) => task(&mut self.engine),
                Ok(Command::Urgent(task)) => {
                    task(&mut self.engine);
                    if std::mem::take(&mut self.cut) {
                        self.due = Some(Instant::now());
                    }
                }
                Ok(Command::Changed) => self.changed(),
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return self.engine,
                Err(RecvTimeoutError::Timeout) => {}
            }
            let now = Instant::now();
            if [self.due, self.every]
                .into_iter()
                .flatten()
                .any(|at| at <= now)
            {
                self.due = None;
                self.changed_since = None;
                self.watch();
                let result = self.engine.sync_once();
                // A watcher of a folder which went away is made anew once it is back.
                if matches!(&result, Ok(r) if r.status == Status::FolderMissing) {
                    self.watching = None;
                }
                self.cut = matches!(&result, Ok(r) if r.status == Status::Interrupted);
                // Changes left over are looked at again once they are still. What stopped the
                // cycle (no connection, a full disk) waits for the next trigger instead.
                if matches!(&result, Ok(r) if r.status == Status::Syncing && r.at_once) {
                    // the next large file
                    self.due = Some(Instant::now());
                    self.retries = 0;
                } else if matches!(&result, Ok(r) if r.status == Status::Syncing) {
                    if let Some(still) = self.triggers.watch {
                        self.due = Some(Instant::now() + retry_delay(still, self.retries));
                        self.retries = self.retries.saturating_add(1);
                    }
                } else {
                    self.retries = 0;
                }
                self.every = self.triggers.interval.map(|i| Instant::now() + i);
                report(result);
            }
        }
    }
}

impl Runner {
    /// Nothing is synchronised until a trigger or [`Runner::sync_now`] says so. `report` gets the
    /// result of every cycle, on the runner's thread.
    pub fn start(
        engine: Engine,
        triggers: Triggers,
        report: impl Fn(Result<SyncReport, EngineError>) + Send + 'static,
    ) -> Self {
        let (commands, receive) = mpsc::channel();
        let sender = commands.clone();
        let watch_failed = Arc::new(AtomicBool::new(false));
        let failed = watch_failed.clone();
        let interrupt = engine.interrupt_handle();
        let thread = thread::spawn(move || {
            let mut state = State {
                engine,
                commands: sender,
                triggers: Triggers::default(),
                watching: None,
                watch_failed: failed,
                due: None,
                changed_since: None,
                every: None,
                retries: 0,
                cut: false,
            };
            state.set(triggers);
            state.run(receive, report)
        });
        Self {
            commands,
            thread: Some(thread),
            watch_failed,
            interrupt,
        }
    }

    /// Whether it is to watch the folder and could not (too many folders, the folder away): local
    /// changes then wait for the interval.
    pub fn watch_failed(&self) -> bool {
        self.watch_failed.load(Ordering::Relaxed)
    }

    pub fn sync_now(&self) {
        let _ = self.commands.send(Command::SyncNow);
    }

    pub fn set_triggers(&self, triggers: Triggers) {
        let _ = self.commands.send(Command::Triggers(triggers));
    }

    /// `task` runs between two cycles.
    pub fn run(&self, task: impl FnOnce(&mut Engine) + Send + 'static) {
        let _ = self.commands.send(Command::Run(Box::new(task)));
    }

    /// [`Runner::run`] without waiting for the whole cycle which is running: it ends at the next
    /// file boundary, and after `task` another one goes on. For what cannot wait.
    pub fn interrupt_then(&self, task: impl FnOnce(&mut Engine) + Send + 'static) {
        self.interrupt.request();
        let interrupt = self.interrupt.clone();
        let task = move |engine: &mut Engine| {
            interrupt.withdraw();
            task(engine);
        };
        let _ = self.commands.send(Command::Urgent(Box::new(task)));
    }

    /// The running cycle ends at its next file boundary.
    pub fn stop(mut self) -> Option<Engine> {
        self.interrupt.request();
        let _ = self.commands.send(Command::Stop);
        let engine = self.thread.take().and_then(|t| t.join().ok());
        self.interrupt.withdraw();
        engine
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        self.interrupt.request();
        let _ = self.commands.send(Command::Stop);
        let _ = thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_of_excluded_files_do_not_count() {
        let root = Path::new("folder");
        let excludes = Excludes::of(&FolderSettings::default()).unwrap();
        let matters = |rel: &str| matters(root, &excludes, false, &root.join(rel));
        for path in ["a.md", ".obsidian/app.json", "d/e.md"] {
            assert!(matters(path), "{path}");
        }
        for path in [
            ".pino-sync/tmp/x",
            ".git/index",
            ".obsidian/workspace.json",
            "a.tmp",
        ] {
            assert!(!matters(path), "{path}");
        }
    }

    #[test]
    fn only_the_apps_settings_and_migrations_count_for_app_settings() {
        let root = Path::new("works");
        let excludes = Excludes::app_settings::<&str>(&[]);
        let matters = |rel: &str| matters(root, &excludes, true, &root.join(rel));
        for path in [
            "fixplor",
            "disnans/drafts",
            "fixplor/settings.jsonc",
            "fixplor/local/migration-state.json",
            "fixplor/app/local/migration-state.json",
            "kakiume/user/user_dictionary.tsv",
            "kakiume/app/local/migration-state.json",
        ] {
            assert!(matters(path), "{path}");
        }
        for path in [
            "fixplor/logs/app.log",
            "fixplor/local/window-state.json",
            "pinohub/local/sync/state/x.db-wal",
            "pinohub/logs/app.log",
            // what is typed does not start a synchronisation: it goes with the next one
            "kakiume/app/learning.tsv",
            "kakiume/app/logs/ime.log",
            ".pino-sync/tmp/x",
        ] {
            assert!(!matters(path), "{path}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_a_link_leads_to_is_not_watched() {
        let dir = std::env::temp_dir().join(format!("pino-sync-watch-{}", crate::fsutil::unique()));
        let (root, outside) = (dir.join("root"), dir.join("outside"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        let (send, changes) = mpsc::channel();
        let _watching = watcher(root.clone(), false, Arc::default(), send).unwrap();
        std::fs::write(outside.join("a.md"), "a").unwrap();
        let noticed = changes.recv_timeout(Duration::from_millis(500));
        assert!(noticed.is_err(), "a change outside was noticed");
        std::fs::write(root.join("b.md"), "b").unwrap();
        assert!(changes.recv_timeout(Duration::from_secs(30)).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_stays_left_over_is_tried_less_often() {
        let still = Duration::from_secs(3);
        assert_eq!(retry_delay(still, 0), still);
        assert_eq!(retry_delay(still, 2), still * 4);
        assert_eq!(retry_delay(still, 40), LONGEST_RETRY);
        assert_eq!(retry_delay(LONGEST_RETRY * 2, 3), LONGEST_RETRY * 2);
    }
}
