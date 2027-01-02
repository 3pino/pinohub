//! The capture's process: lan-mouse's capture at the edges it is told, and what it takes on its stdout. Apart
//! from the app, because a capture which hangs keeps the input until its process ends (development/share.md).
//!
//! stdin: `sides <side,...>` (the edges to watch, none: empty), `release` (the input comes back). It ends when
//! stdin does. stdout: `ready`, `alive`, `error <why>`, `enter <side> [<ratio along the edge>]`, `leave`, and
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

/// A main loop silent for this long is stuck, and the process ends itself to give the input back.
const STUCK_AFTER: Duration = Duration::from_secs(3);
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
}

impl Keys {
    fn clear(&mut self) {
        self.held.clear();
        self.tapped.clear();
    }

    fn chord(&self, key: u32) -> bool {
        key == ESC
            && SHIFT.iter().any(|k| self.held.contains(k))
            && META.iter().any(|k| self.held.contains(k))
    }

    /// What the target is told of this key.
    fn lines(&mut self, key: u32, down: bool, jis: bool) -> Vec<String> {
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
    // Which of SIDES are watched: the capture's handle is the index
    let mut watched = [false; 4];
    let mut keys = Keys::default();
    let mut jis = false;
    // The input is over there
    let mut over = false;
    out("ready");

    loop {
        tokio::select! {
            _ = tick.tick() => {
                beat.store(start.elapsed().as_millis() as u64, Ordering::SeqCst);
                out("alive");
                if over && platform::elsewhere() {
                    capture.release().await.map_err(|e| e.to_string())?;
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
                        for (id, (name, position)) in SIDES.into_iter().enumerate() {
                            let wanted = rest.split(',').any(|side| side == name);
                            if wanted == watched[id] {
                                continue;
                            }
                            let done = if wanted {
                                capture.create(id as u64, position).await
                            } else {
                                capture.destroy(id as u64).await
                            };
                            done.map_err(|e| e.to_string())?;
                            watched[id] = wanted;
                        }
                    }
                    "release" => {
                        capture.release().await.map_err(|e| e.to_string())?;
                        keys.clear();
                        over = false;
                    }
                    _ => {}
                }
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
                            capture.release().await.map_err(|e| e.to_string())?;
                            continue;
                        }
                        over = true;
                        jis = platform::jis();
                        match platform::ratio(side) {
                            Some(ratio) => out(&format!("enter {side} {ratio:.3}")),
                            None => out(&format!("enter {side}")),
                        }
                        out(if jis { "layout jis" } else { "layout us" });
                    }
                    CaptureEvent::End => {
                        keys.clear();
                        over = false;
                        out("leave");
                    }
                    CaptureEvent::Input(Event::Keyboard(KeyboardEvent::Key { key, state, .. })) => {
                        if state != 0 && keys.chord(key) {
                            capture.release().await.map_err(|e| e.to_string())?;
                            keys.clear();
                            over = false;
                            out("leave");
                            continue;
                        }
                        for line in keys.lines(key, state != 0, jis) {
                            out(&line);
                        }
                    }
                    CaptureEvent::Input(Event::Keyboard(KeyboardEvent::Modifiers { .. })) => {}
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
