//! The desktop's watch (Windows): while an extra screen is used, and for a minute after its end, the desktop is asked
//! for a pixel twice a second, and `display.log` says when it does not answer.
//!
//! What it found once: the end of a use disabled the virtual monitor's device while the monitor was on the desktop,
//! and Windows' compositor (DWM) stopped for good. Every window froze, `GetPixel` on the screen did not return, and
//! new processes still started. The log then says `the desktop does not answer`, after which step of the end.
//!
//! Two threads: one asks (and may hang in the call), the other looks at the clock and writes the log. A thread that
//! hangs in the call stays until the desktop answers again (the graphics reset, `Win` + `Ctrl` + `Shift` + `B`).

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long after the last use (and its end) the desktop is still watched.
const AFTER: Duration = Duration::from_secs(60);
/// A call that has not returned after this long: the desktop does not answer.
const STUCK: Duration = Duration::from_secs(3);
/// A call that returned, but took this long: the desktop was slow.
const SLOW: Duration = Duration::from_secs(1);
/// While it does not answer, it is said again this often.
const AGAIN: Duration = Duration::from_secs(30);
const ASK_EVERY: Duration = Duration::from_millis(500);
const LOOK_EVERY: Duration = Duration::from_millis(250);

/// What the asking thread is doing, and what it saw last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    /// The driver's adapter is there (its device is enabled).
    pub adapter: bool,
    /// Its monitor is on the desktop.
    pub on_desktop: bool,
    /// The monitors on the desktop.
    pub monitors: i32,
}

impl Seen {
    pub fn describe(self) -> String {
        format!(
            "virtual adapter {}, its monitor {}, {} monitor(s) on the desktop",
            if self.adapter { "on" } else { "off" },
            if self.on_desktop {
                "on the desktop"
            } else {
                "not on the desktop"
            },
            self.monitors
        )
    }
}

struct State {
    /// The uses (and ends of uses) going on now.
    holders: usize,
    /// Watched until then after the last one.
    until: Option<Instant>,
    /// Which watch runs (0: none). A new one starts when the old one is over.
    run: u64,
    /// The call the asking thread is in, and since when.
    asking: Option<(&'static str, Instant)>,
    seen: Option<Seen>,
    /// What the last step of a use was (`display.log` says it with the desktop's state).
    last_step: &'static str,
}

static STATE: Mutex<State> = Mutex::new(State {
    holders: 0,
    until: None,
    run: 0,
    asking: None,
    seen: None,
    last_step: "",
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Keeps the desktop watched while it lives, and for [AFTER] after.
pub struct Hold(());

impl Drop for Hold {
    fn drop(&mut self) {
        let mut s = state();
        s.holders = s.holders.saturating_sub(1);
        s.until = Some(Instant::now() + AFTER);
    }
}

/// Watches the desktop until the hold and [AFTER] are over.
pub fn hold() -> Hold {
    let start = {
        let mut s = state();
        s.holders += 1;
        if s.run == 0 {
            s.run = next_run();
            s.asking = None;
            Some(s.run)
        } else {
            None
        }
    };
    if let Some(run) = start {
        begin(run);
    }
    Hold(())
}

/// Says what the end of a use is doing now: when the desktop stops answering, the log says after which step.
pub fn step(what: &'static str) {
    state().last_step = what;
}

fn next_run() -> u64 {
    static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Whether the watch `run` is to go on (ends it when it is over).
fn going(run: u64) -> bool {
    let mut s = state();
    if s.run != run {
        return false;
    }
    let over = s.holders == 0 && s.until.is_some_and(|until| Instant::now() >= until);
    if over {
        s.run = 0;
    }
    !over
}

/// What the log says about a call that has not returned for `waited`, or that returned after it.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Fine,
    /// Not answering now; said first, or again after [AGAIN].
    Stuck,
    /// Not answering, said already.
    StillStuck,
}

/// What to say about the call in progress: `said` is when it was last said that it does not answer.
pub fn verdict(waited: Duration, said: Option<Duration>) -> Verdict {
    if waited < STUCK {
        return Verdict::Fine;
    }
    match said {
        None => Verdict::Stuck,
        Some(since) if since >= AGAIN => Verdict::Stuck,
        Some(_) => Verdict::StillStuck,
    }
}

#[cfg(windows)]
fn begin(run: u64) {
    use super::log::line;
    // The one that asks: it may hang in a call, until the desktop answers again
    let _ = std::thread::Builder::new()
        .name("pinohub-desktop-ask".into())
        .spawn(move || {
            while going(run) {
                let seen = ask("the display devices", super::vdd::desktop_state);
                state().seen = Some(seen);
                ask("a pixel of the screen", super::vdd::read_pixel);
                std::thread::sleep(ASK_EVERY);
            }
        });
    // The one that looks: it never calls the desktop, and writes the log
    let _ = std::thread::Builder::new()
        .name("pinohub-desktop-look".into())
        .spawn(move || {
            let mut shown: Option<Seen> = None;
            // When it was said that the desktop does not answer, and what it was in then
            let mut said: Option<(Instant, &'static str, Instant)> = None;
            loop {
                let (asking, seen, step, current) = {
                    let s = state();
                    (s.asking, s.seen, s.last_step, s.run == run)
                };
                if seen != shown {
                    if let Some(seen) = seen {
                        line(&format!("desktop: {}", seen.describe()));
                    }
                    shown = seen;
                }
                match asking {
                    Some((call, since)) => {
                        let waited = since.elapsed();
                        let last = said.map(|(at, _, _)| at.elapsed());
                        match verdict(waited, last) {
                            Verdict::Fine | Verdict::StillStuck => {}
                            Verdict::Stuck => {
                                line(&format!(
                                    "the desktop does not answer: {call} has not returned for {:.1} s (the last step: {})",
                                    waited.as_secs_f32(),
                                    if step.is_empty() { "-" } else { step }
                                ));
                                said = Some((Instant::now(), call, since));
                            }
                        }
                    }
                    None => {
                        if let Some((_, call, since)) = said.take() {
                            line(&format!(
                                "the desktop answers again: {call} returned after {:.1} s",
                                since.elapsed().as_secs_f32()
                            ));
                        }
                    }
                }
                if !current || !going(run) {
                    if let Some((_, call, since)) = said {
                        line(&format!(
                            "the watch of the desktop ends while it does not answer ({call}, {:.0} s)",
                            since.elapsed().as_secs_f32()
                        ));
                    }
                    break;
                }
                std::thread::sleep(LOOK_EVERY);
            }
        });
}

/// One call to the desktop, with the asking thread's state around it (and a word when it was slow).
#[cfg(windows)]
fn ask<T>(call: &'static str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    state().asking = Some((call, start));
    let result = work();
    state().asking = None;
    let took = start.elapsed();
    if (SLOW..STUCK).contains(&took) {
        super::log::line(&format!(
            "the desktop was slow: {call} took {:.1} s",
            took.as_secs_f32()
        ));
    }
    result
}

#[cfg(not(windows))]
fn begin(run: u64) {
    let _ = run;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_that_does_not_return_is_said_once_and_again_after_a_while() {
        let s = Duration::from_secs;
        assert_eq!(verdict(s(1), None), Verdict::Fine);
        assert_eq!(verdict(s(3), None), Verdict::Stuck);
        assert_eq!(verdict(s(10), Some(s(7))), Verdict::StillStuck);
        assert_eq!(verdict(s(40), Some(s(30))), Verdict::Stuck);
    }

    #[test]
    fn the_desktop_state_reads_as_a_line() {
        let seen = Seen {
            adapter: true,
            on_desktop: false,
            monitors: 1,
        };
        assert_eq!(
            seen.describe(),
            "virtual adapter on, its monitor not on the desktop, 1 monitor(s) on the desktop"
        );
    }
}
