//! The mouse and keyboard at the edges of this PC's screens.

mod child;
#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;

use super::wire::Side;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use tokio::time::{timeout_at, Instant};

const ARG: &str = "--share-capture";
/// The process says `alive` twice a second: one which says nothing this long is ended, which gives the input back.
const SILENCE: Duration = Duration::from_secs(3);

/// Runs the capture when this process was started for it.
pub fn process() -> Option<i32> {
    (std::env::args().nth(1).as_deref() == Some(ARG)).then(child::run)
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Ready,
    /// The pointer left through this edge, at this part of its length when the OS says.
    Enter(Side, Option<f64>),
    /// A line for the target.
    Input(String),
    /// The input is back on this PC.
    Leave,
    /// The process ended, with what it said about it.
    Closed(String),
}

fn event(line: &str) -> Option<Event> {
    let mut words = line.split(' ');
    match words.next()? {
        "ready" => Some(Event::Ready),
        "alive" => None,
        "enter" => {
            let side = Side::parse(words.next()?)?;
            Some(Event::Enter(
                side,
                words.next().and_then(|r| r.parse().ok()),
            ))
        }
        "leave" => Some(Event::Leave),
        "layout" | "key" | "btn" | "move" | "wheel" => Some(Event::Input(line.to_owned())),
        _ => None,
    }
}

/// The capture's process. Dropped, it ends, and the input is this PC's again.
pub struct Capture {
    commands: mpsc::UnboundedSender<String>,
    task: tauri::async_runtime::JoinHandle<()>,
}

impl Capture {
    pub fn start(events: mpsc::UnboundedSender<Event>) -> Result<Capture, String> {
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        tauri_kit::session_end::check().map_err(|e| e.to_string())?;
        let mut command = Command::new(program);
        command.arg(ARG);
        Ok(Capture::run(command, events))
    }

    /// This end of the capture's process, which `command` starts.
    fn run(mut command: Command, events: mpsc::UnboundedSender<Event>) -> Capture {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let (commands, mut queued) = mpsc::unbounded_channel::<String>();
        let task = tauri::async_runtime::spawn(async move {
            let why = match command.spawn() {
                Err(e) => e.to_string(),
                Ok(mut child) => {
                    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take())
                    else {
                        return;
                    };
                    let mut lines = BufReader::new(stdout).lines();
                    let mut why = String::new();
                    let mut heard = Instant::now();
                    loop {
                        tokio::select! {
                            // Counted from the last line of the process: what is sent to it in between says
                            // nothing about it
                            line = timeout_at(heard + SILENCE, lines.next_line()) => {
                                let Ok(line) = line else { break "no answer".into() };
                                let Ok(Some(line)) = line else { break why };
                                heard = Instant::now();
                                match line.split_once(' ') {
                                    Some(("error", error)) => why = error.to_owned(),
                                    // The process cannot write the app's log itself
                                    Some(("note", note)) => crate::diag::warn("share", note),
                                    _ => {
                                        if let Some(event) = event(&line) {
                                            let _ = events.send(event);
                                        }
                                    }
                                }
                            }
                            command = queued.recv() => {
                                let Some(command) = command else { break why };
                                let line = format!("{command}\n");
                                if stdin.write_all(line.as_bytes()).await.is_err() {
                                    break why;
                                }
                            }
                        }
                    }
                }
            };
            // The process is killed before this is told: the input is back
            let _ = events.send(Event::Closed(why));
        });
        Capture { commands, task }
    }

    /// The edges which lead to another device now.
    pub fn watch(&self, sides: &[Side]) {
        let names: Vec<&str> = sides.iter().map(|side| side.name()).collect();
        let _ = self.commands.send(format!("sides {}", names.join(",")));
    }

    /// The input comes back to this PC.
    pub fn release(&self) {
        let _ = self.commands.send("release".into());
    }

    /// The caller is at work: a process which stops hearing this gives the input back (child.rs).
    pub fn alive(&self) {
        let _ = self.commands.send("alive".into());
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_of_the_capture_are_read() {
        assert_eq!(
            event("enter right 0.250"),
            Some(Event::Enter(Side::Right, Some(0.25)))
        );
        assert_eq!(event("enter left"), Some(Event::Enter(Side::Left, None)));
        assert_eq!(event("leave"), Some(Event::Leave));
        assert_eq!(event("key 30 1"), Some(Event::Input("key 30 1".into())));
        assert_eq!(event("alive"), None);
        assert_eq!(event("enter middle"), None);
    }

    /// A process which is stopped as a whole says nothing, and its own watch cannot run: the app ends it, which
    /// gives the input back, though the app keeps telling it `alive`.
    #[cfg(unix)]
    #[test]
    fn a_stopped_capture_is_ended_while_the_app_keeps_talking() {
        let mut command = Command::new("sh");
        command.args(["-c", "echo ready; kill -STOP $$"]);
        let (events, mut told) = mpsc::unbounded_channel();
        tauri::async_runtime::block_on(async {
            let capture = Capture::run(command, events);
            assert_eq!(told.recv().await, Some(Event::Ready));
            let end = Instant::now() + SILENCE * 3;
            let mut beat = tokio::time::interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    _ = beat.tick() => capture.alive(),
                    event = told.recv() => {
                        assert_eq!(event, Some(Event::Closed("no answer".into())));
                        break;
                    }
                    _ = tokio::time::sleep_until(end) => panic!("the capture was not ended"),
                }
            }
        });
    }
}
