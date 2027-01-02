//! The capture's process: lan-mouse's capture at the edges it is told, and what it takes on its stdout. Apart
//! from the app, because a capture which hangs keeps the input until its process ends (development/share.md).
//!
//! stdin: `sides <side,...>` (the edges to watch, none: empty), `release` (the input comes back), `alive` (the
//! app is at work: while the input is taken, silence gives it back). It ends when stdin does. stdout: `ready`,
//! `alive`, `error <why>`, `note <for the app's log>`, `enter <side> [<ratio along the edge>]`, `leave`, and
//! between those two the lines for the target (`layout`, `key`, `btn`, `move`, `wheel`).

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use input_capture::{CaptureEvent, InputCapture, Position};
use input_event::{Event, KeyboardEvent, PointerEvent};
use tokio::sync::mpsc;

use super::platform;

const ESC: u32 = 1;
const SHIFT: [u32; 2] = [42, 54];
const META: [u32; 2] = [125, 126];
/// XKB's bits of the same two in a `Modifiers` event.
const SHIFT_MASK: u32 = 0x01;
const META_MASK: u32 = 0x40;

/// A main loop silent for this long is stuck, and the process ends itself to give the input back.
const STUCK_AFTER: Duration = Duration::from_secs(3);
/// The app says `alive` each second: one which is silent this long while it has the input is stuck.
const ORPHANED_AFTER: Duration = Duration::from_secs(3);
const BEAT: Duration = Duration::from_millis(500);

const SIDES: [(&str, Position); 4] = [
    ("left", Position::Left),
    ("right", Position::Right),
    ("top", Position::Top),
    ("bottom", Position::Bottom),
];

fn out(line: &str) {
    let mut stdout = std::io::stdout().lock();
    if writeln!(stdout, "{line}")
        .and_then(|()| stdout.flush())
        .is_err()
    {
        // Nobody reads any more: the input must not stay taken
        std::process::exit(2);
    }
}

pub fn run() -> i32 {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let result = match runtime {
        Ok(runtime) => runtime.block_on(capture()),
        Err(e) => Err(e.to_string()),
    };
    match result {
        Ok(()) => 0,
        Err(why) => {
            out(&format!("error {why}"));
            1
        }
    }
}

/// The input comes back to this PC.
async fn give_back(capture: &mut InputCapture) -> Result<(), String> {
    capture.release().await.map_err(|e| e.to_string())?;
    note(platform::keyboard_back());
    Ok(())
}

/// What did not work, for the app's log: nobody reads this process's stderr.
fn note(done: Result<(), String>) {
    if let Err(why) = done {
        out(&format!("note {why}"));
    }
}

fn watch(beat: Arc<AtomicU64>, start: Instant) {
    std::thread::spawn(move || loop {
        std::thread::sleep(BEAT);
        let last = Duration::from_millis(beat.load(Ordering::SeqCst));
        if start.elapsed().saturating_sub(last) > STUCK_AFTER {
            std::process::exit(3);
        }
    });
}

/// The keys which are down, as told to the target.
#[derive(Default)]
struct Keys {
    held: HashSet<u32>,
    /// Keys whose press was already sent with its release ([`platform::releases`]).
    tapped: HashSet<u32>,
    /// Shift and Meta which were down when the edge was crossed, where the OS is asked for them: they count for
    /// the way back, and the target is not told of them.
    before: HashSet<u32>,
    /// The modifiers the compositor says are down, where it tells them.
    modifiers: u32,
}

impl Keys {
    fn clear(&mut self) {
        self.held.clear();
        self.tapped.clear();
        self.before.clear();
        self.modifiers = 0;
    }

    fn chord(&self, key: u32) -> bool {
        let down = |keys: [u32; 2], mask: u32| {
            self.modifiers & mask != 0
                || keys
                    .iter()
                    .any(|k| self.held.contains(k) || self.before.contains(k))
        };
        key == ESC && down(SHIFT, SHIFT_MASK) && down(META, META_MASK)
    }

    /// What the target is told of this key.
    fn lines(&mut self, key: u32, down: bool, jis: bool) -> Vec<String> {
        if !down {
            self.before.remove(&key);
        }
        if !platform::releases(key, jis) {
            if !down {
                self.tapped.remove(&key);
            } else if self.tapped.insert(key) {
                return vec![format!("key {key} 1"), format!("key {key} 0")];
            }
            return Vec::new();
        }
        let changed = if down {
            self.held.insert(key)
        } else {
            self.held.remove(&key)
        };
        // A key which repeats comes down again and again: the target repeats it itself
        if changed {
            vec![format!("key {key} {}", u8::from(down))]
        } else {
            Vec::new()
        }
    }
}

fn pointer_line(event: PointerEvent) -> Option<String> {
    match event {
        PointerEvent::Motion { dx, dy, .. } => Some(format!("move {dx:.2} {dy:.2}")),
        PointerEvent::Button { button, state, .. } => Some(format!("btn {button} {state}")),
        // Wayland's 15 units are one notch of a wheel, which is 120 here
        PointerEvent::Axis { axis, value, .. } => {
            let v120 = (value * 8.0).round() as i32;
            (v120 != 0).then(|| format!("wheel {axis} {v120}"))
        }
        PointerEvent::AxisDiscrete120 { axis, value } => Some(format!("wheel {axis} {value}")),
    }
}

/// Looks whether the pointer is on the edges which are wanted and not yet watched: they are watched when `clear`
/// says that it is not ([`platform::when_clear`]). One look at a time: the surfaces of a second one would cover
/// the first's where they cross.
fn look(
    wanted: &[bool; 4],
    watched: &[bool; 4],
    looking: &mut Vec<usize>,
    clear: &mpsc::UnboundedSender<Result<(), String>>,
) {
    if !looking.is_empty() {
        return;
    }
    *looking = (0..SIDES.len())
        .filter(|&id| wanted[id] && !watched[id])
        .collect();
    if looking.is_empty() {
        return;
    }
    let sides = looking.iter().map(|&id| SIDES[id].0).collect();
    let clear = clear.clone();
    platform::when_clear(sides, move |seen| {
        let _ = clear.send(seen);
    });
}

async fn capture() -> Result<(), String> {
    let mut capture = InputCapture::new(None, Arc::new(Mutex::new(None)))
        .await
        .map_err(|e| e.to_string())?;
    let (sender, mut commands) = mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    let start = Instant::now();
    let beat = Arc::new(AtomicU64::new(0));
    watch(beat.clone(), start);
    let mut tick = tokio::time::interval(BEAT);
    // Which of SIDES the app wants, and which are watched: the capture's handle is the index
    let mut wanted = [false; 4];
    let mut watched = [false; 4];
    // The ones which wait for the pointer to be off them
    let mut looking = Vec::new();
    let (clear, mut cleared) = mpsc::unbounded_channel::<Result<(), String>>();
    let mut keys = Keys::default();
    let mut jis = false;
    // The input is over there
    let mut over = false;
    // When the app last said `alive`
    let mut heard = Instant::now();
    out("ready");

    loop {
        tokio::select! {
            _ = tick.tick() => {
                beat.store(start.elapsed().as_millis() as u64, Ordering::SeqCst);
                out("alive");
                // The input went where the capture sees nothing, or the app is stuck and would take nothing of what
                // is typed: either way it would stay away
                if over && (platform::elsewhere() || heard.elapsed() > ORPHANED_AFTER) {
                    give_back(&mut capture).await?;
                    keys.clear();
                    over = false;
                    out("leave");
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { break };
                let (word, rest) = command.split_once(' ').unwrap_or((command.as_str(), ""));
                match word {
                    "sides" => {
                        for (id, (name, _)) in SIDES.into_iter().enumerate() {
                            wanted[id] = rest.split(',').any(|side| side == name);
                            if watched[id] && !wanted[id] {
                                capture.destroy(id as u64).await.map_err(|e| e.to_string())?;
                                watched[id] = false;
                            }
                        }
                        look(&wanted, &watched, &mut looking, &clear);
                    }
                    "release" => {
                        if over {
                            give_back(&mut capture).await?;
                        }
                        keys.clear();
                        over = false;
                    }
                    "alive" => heard = Instant::now(),
                    _ => {}
                }
            }
            Some(seen) = cleared.recv() => {
                // Watched all the same where the pointer could not be looked for
                note(seen);
                for id in std::mem::take(&mut looking) {
                    if wanted[id] && !watched[id] {
                        capture.create(id as u64, SIDES[id].1).await.map_err(|e| e.to_string())?;
                        watched[id] = true;
                    }
                }
                // What was wanted since then
                look(&wanted, &watched, &mut looking, &clear);
            }
            event = capture.next() => {
                let Some(event) = event else { break };
                let (id, event) = event.map_err(|e| e.to_string())?;
                match event {
                    CaptureEvent::Begin => {
                        keys.clear();
                        let Some((side, _)) = SIDES.get(id as usize) else { continue };
                        // A drag to the edge does not cross: the target never got the button down
                        if platform::button_held() || platform::elsewhere() {
                            give_back(&mut capture).await?;
                            continue;
                        }
                        keys.before = platform::modifiers_down().into_iter().collect();
                        over = true;
                        heard = Instant::now();
                        jis = platform::jis();
                        match platform::ratio(side) {
                            Some(ratio) => out(&format!("enter {side} {ratio:.3}")),
                            None => out(&format!("enter {side}")),
                        }
                        out(if jis { "layout jis" } else { "layout us" });
                    }
                    CaptureEvent::End => {
                        note(platform::keyboard_back());
                        keys.clear();
                        over = false;
                        out("leave");
                    }
                    CaptureEvent::Input(Event::Keyboard(KeyboardEvent::Key { key, state, .. })) => {
                        if state != 0 && keys.chord(key) {
                            give_back(&mut capture).await?;
                            keys.clear();
                            over = false;
                            out("leave");
                            continue;
                        }
                        for line in keys.lines(key, state != 0, jis) {
                            out(&line);
                        }
                    }
                    CaptureEvent::Input(Event::Keyboard(KeyboardEvent::Modifiers {
                        depressed,
                        ..
                    })) => keys.modifiers = depressed,
                    CaptureEvent::Input(Event::Pointer(pointer)) => {
                        if let Some(line) = pointer_line(pointer) {
                            out(&line);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeating_key_is_told_once() {
        let mut keys = Keys::default();
        assert_eq!(keys.lines(30, true, false), ["key 30 1"]);
        assert!(keys.lines(30, true, false).is_empty());
        assert_eq!(keys.lines(30, false, false), ["key 30 0"]);
        assert!(keys.lines(30, false, false).is_empty());
    }

    #[test]
    fn meta_shift_esc_is_the_way_back() {
        let mut keys = Keys::default();
        keys.lines(125, true, false);
        assert!(!keys.chord(ESC));
        keys.lines(54, true, false);
        assert!(keys.chord(ESC));
        assert!(!keys.chord(30));
        keys.lines(125, false, false);
        assert!(!keys.chord(ESC));
    }

    #[test]
    fn meta_and_shift_held_before_the_edge_count() {
        // As the compositor tells them
        let mut keys = Keys {
            modifiers: SHIFT_MASK | META_MASK,
            ..Keys::default()
        };
        assert!(keys.chord(ESC));
        keys.modifiers = SHIFT_MASK;
        assert!(!keys.chord(ESC));
        // As the OS is asked for them: the target is told nothing of them
        let mut keys = Keys {
            before: [42, 125].into(),
            ..Keys::default()
        };
        assert!(keys.chord(ESC));
        assert!(keys.lines(125, false, false).is_empty());
        assert!(!keys.chord(ESC));
    }

    #[test]
    fn a_wheel_of_both_kinds_is_told_in_120ths_of_a_notch() {
        let axis = PointerEvent::Axis {
            time: 0,
            axis: 0,
            value: -15.0,
        };
        assert_eq!(pointer_line(axis).unwrap(), "wheel 0 -120");
        let notch = PointerEvent::AxisDiscrete120 {
            axis: 1,
            value: 120,
        };
        assert_eq!(pointer_line(notch).unwrap(), "wheel 1 120");
    }
}
