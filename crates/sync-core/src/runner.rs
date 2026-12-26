//! Runs an engine on its own thread. When to synchronise is the host's choice and can change at
//! any time: at an interval, when local files change, both, or only when asked
//! ([`Runner::sync_now`]).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use pinohub_sync_protocol::path::MARKER_DIR;

use crate::{Engine, EngineError, SyncReport};

/// When to synchronise by itself. The default: never.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Triggers {
    /// Every so often.
    pub interval: Option<Duration>,
    /// When files of the folder change, after they have been still for this long.
    pub watch: Option<Duration>,
}

/// A change which never becomes still is synchronised after this long.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

type Task = Box<dyn FnOnce(&mut Engine) + Send>;

enum Command {
    SyncNow,
    Triggers(Triggers),
    Run(Task),
    Changed,
    Stop,
}

pub struct Runner {
    commands: Sender<Command>,
    thread: Option<JoinHandle<Engine>>,
}

fn in_marker_dir(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root)
        .is_ok_and(|rel| rel.starts_with(MARKER_DIR))
}

fn watcher(root: PathBuf, commands: Sender<Command>) -> notify::Result<RecommendedWatcher> {
    let base = root.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        // Reading is not a change; the engine's own temporary files are not either.
        let changed = match event {
            Ok(event) => {
                !matches!(event.kind, EventKind::Access(_))
                    && (event.paths.is_empty()
                        || event.paths.iter().any(|p| !in_marker_dir(&base, p)))
            }
            // events were lost: look at everything
            Err(_) => true,
        };
        if changed {
            let _ = commands.send(Command::Changed);
        }
    })?;
    watcher.watch(&root, RecursiveMode::Recursive)?;
    Ok(watcher)
}

struct State {
    engine: Engine,
    commands: Sender<Command>,
    triggers: Triggers,
    watching: Option<RecommendedWatcher>,
    /// When the next cycle is due because of a change or a request.
    due: Option<Instant>,
    changed_since: Option<Instant>,
    every: Option<Instant>,
}

impl State {
    fn set(&mut self, triggers: Triggers) {
        self.triggers = triggers;
        self.every = triggers.interval.map(|i| Instant::now() + i);
        self.watching = None;
        if triggers.watch.is_some() {
            // Without a watcher (too many folders, the folder away) the interval remains.
            self.watching = watcher(self.engine.config().root.clone(), self.commands.clone()).ok();
        }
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
                Ok(Command::SyncNow) => self.due = Some(Instant::now()),
                Ok(Command::Triggers(triggers)) => self.set(triggers),
                Ok(Command::Run(task)) => task(&mut self.engine),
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
                let result = self.engine.sync_once();
                // Changes left over are looked at again once they are still.
                if let (Ok(r), Some(still)) = (&result, self.triggers.watch) {
                    if r.pending > 0 {
                        self.due = Some(Instant::now() + still);
                    }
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
        let thread = thread::spawn(move || {
            let mut state = State {
                engine,
                commands: sender,
                triggers: Triggers::default(),
                watching: None,
                due: None,
                changed_since: None,
                every: None,
            };
            state.set(triggers);
            state.run(receive, report)
        });
        Self {
            commands,
            thread: Some(thread),
        }
    }

    pub fn sync_now(&self) {
        let _ = self.commands.send(Command::SyncNow);
    }

    pub fn set_triggers(&self, triggers: Triggers) {
        let _ = self.commands.send(Command::Triggers(triggers));
    }

    /// Runs `task` with the engine, between two cycles (approve, revert, pause and so on).
    pub fn run(&self, task: impl FnOnce(&mut Engine) + Send + 'static) {
        let _ = self.commands.send(Command::Run(Box::new(task)));
    }

    /// Ends the thread after the cycle which is running, and returns the engine.
    pub fn stop(mut self) -> Option<Engine> {
        let _ = self.commands.send(Command::Stop);
        self.thread.take().and_then(|t| t.join().ok())
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
