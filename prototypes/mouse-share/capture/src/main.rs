//! Takes the mouse and keyboard at a screen edge with lan-mouse's capture, and logs what it gets.
//!
//! `mouse-share-proto <left|right|top|bottom> [--log <file>] [--no-watchdog]`
//!
//! Meta+Shift+Esc gives the input back. Lines on stdin: `release` (as a return from the other device would), `hang`
//! (the main loop stops, as a bug would make it).

#[cfg(target_os = "linux")]
mod drive;
mod layout;

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use input_capture::{CaptureEvent, InputCapture, Position};
use input_event::{Event, KeyboardEvent, PointerEvent};
use tokio::sync::mpsc;

const ESC: u32 = 1;
const SHIFT: [u32; 2] = [42, 54];
const META: [u32; 2] = [125, 126];

/// How long the main loop may be silent before the process ends itself. The input is taken while the process lives,
/// so a stuck loop would leave the user without a mouse.
const STUCK_AFTER: Duration = Duration::from_secs(3);

#[derive(Clone)]
struct Log(Arc<Mutex<Option<std::fs::File>>>);

impl Log {
    fn line(&self, text: &str) {
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let line = format!("{}.{:03} {text}", time.as_secs() % 100_000, time.subsec_millis());
        println!("{line}");
        let _ = std::io::stdout().flush();
        if let Some(file) = self.0.lock().unwrap().as_mut() {
            let _ = writeln!(file, "{line}");
            let _ = file.flush();
        }
    }
}

fn watch(alive: Arc<AtomicU64>, start: Instant, log: Log) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
        let silent = start.elapsed().saturating_sub(Duration::from_millis(alive.load(Ordering::SeqCst)));
        if silent > STUCK_AFTER {
            log.line("watchdog: the main loop is stuck, exiting");
            std::process::exit(3);
        }
    });
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut position = Position::Right;
    let mut log = Log(Arc::default());
    let mut watchdog = true;
    let mut args = std::env::args().skip(1).peekable();
    #[cfg(target_os = "linux")]
    if args.peek().is_some_and(|arg| arg == "drive") {
        return drive::run();
    }
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "left" => position = Position::Left,
            "right" => position = Position::Right,
            "top" => position = Position::Top,
            "bottom" => position = Position::Bottom,
            "--log" => {
                let path = args.next().ok_or("--log needs a file")?;
                log = Log(Arc::new(Mutex::new(Some(std::fs::File::create(path)?))));
            }
            "--no-watchdog" => watchdog = false,
            other => return Err(format!("unknown argument {other}").into()),
        }
    }

    let mut layouts = layout::Layouts::new()?;
    let mut capture = InputCapture::new(None, Arc::new(Mutex::new(None))).await?;
    capture.create(0, position).await?;
    log.line(&format!("ready {position}"));

    let (sender, mut commands) = mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });

    let start = Instant::now();
    let alive = Arc::new(AtomicU64::new(0));
    if watchdog {
        watch(alive.clone(), start, log.clone());
    }
    let mut beat = tokio::time::interval(Duration::from_millis(500));
    let mut held = HashSet::new();
    let mut open_stdin = true;

    loop {
        tokio::select! {
            _ = beat.tick() => alive.store(start.elapsed().as_millis() as u64, Ordering::SeqCst),
            command = commands.recv(), if open_stdin => match command.as_deref() {
                Some("release") => {
                    capture.release().await?;
                    held.clear();
                    log.line("released: command");
                }
                Some("hang") => {
                    log.line("hanging");
                    loop {
                        std::thread::sleep(Duration::from_secs(60));
                    }
                }
                Some(other) => log.line(&format!("unknown command {other}")),
                None => open_stdin = false,
            },
            event = capture.next() => {
                let Some(event) = event else { break };
                match event?.1 {
                    CaptureEvent::Begin => {
                        held.clear();
                        log.line("begin");
                        if layout::button_held() {
                            capture.release().await?;
                            log.line("released: a mouse button is held");
                            continue;
                        }
                        if let Some(text) = layouts.current(None) {
                            log.line(&format!("layout {text}"));
                        }
                    }
                    CaptureEvent::End => log.line("end"),
                    CaptureEvent::Input(Event::Keyboard(KeyboardEvent::Key { key, state, .. })) => {
                        log.line(&format!("key {key} {state}"));
                        if state == 0 {
                            held.remove(&key);
                            continue;
                        }
                        held.insert(key);
                        let chord = key == ESC
                            && SHIFT.iter().any(|k| held.contains(k))
                            && META.iter().any(|k| held.contains(k));
                        if chord {
                            let pressed = capture.take_pressed_keys();
                            capture.release().await?;
                            held.clear();
                            log.line(&format!("released: chord, keys to lift on the other side: {pressed:?}"));
                        }
                    }
                    CaptureEvent::Input(Event::Keyboard(KeyboardEvent::Modifiers { group, .. })) => {
                        log.line(&format!("modifiers group {group}"));
                        if let Some(text) = layouts.current(Some(group)) {
                            log.line(&format!("layout {text}"));
                        }
                    }
                    CaptureEvent::Input(Event::Pointer(pointer)) => match pointer {
                        PointerEvent::Motion { dx, dy, .. } => log.line(&format!("motion {dx:.1} {dy:.1}")),
                        other => log.line(&format!("pointer {other:?}")),
                    },
                }
            }
        }
    }
    log.line("capture closed");
    Ok(())
}
