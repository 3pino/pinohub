//! The virtual monitor, held by a process of its own: this program again, started with `ARG`.
//!
//! KWin leaves the windows of the program that asked for a stream out of that stream (6.5 and later; it takes them
//! by the process id of the connection, `ScreencastManager::streamOutput`). Were the app to ask itself, its own
//! windows would not be in the picture: moved to the extra screen, they are there for KWin and not on the device.
//! The process of its own has no window. It is the same executable, so KWin gives it the interface as it gives it to
//! the app (`linux/pinohub-app.desktop`).
//!
//! The process says on its standard output what KWin says of the stream (`Said`, one a line). It ends, and the
//! monitor with it, when its standard input ends: when the app closes it, or the app ends however it ends.

use super::kwin::SCREENCAST_SINCE;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_stream_unstable_v1::{
    self, ZkdeScreencastStreamUnstableV1,
};
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_unstable_v1::ZkdeScreencastUnstableV1;

/// The argument that makes this program the process of a monitor, followed by its name, its description, its width
/// and its height.
const ARG: &str = "--virtual-monitor";

/// How long the process may take to end before it is killed.
const END: Duration = Duration::from_secs(3);
/// The pointer is in the picture.
const POINTER_EMBEDDED: u32 = 2;

/// What KWin says of the stream of the monitor, as the process tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// The monitor is there, and this is the PipeWire node of its picture.
    Node(u32),
    Failed(String),
    Closed,
}

impl Said {
    fn line(&self) -> String {
        match self {
            Said::Node(node) => format!("node {node}"),
            Said::Failed(why) => format!("failed {}", why.replace('\n', " ")),
            Said::Closed => "closed".to_string(),
        }
    }

    fn parse(line: &str) -> Option<Self> {
        match line.split_once(' ').unwrap_or((line, "")) {
            ("node", node) => node.parse().ok().map(Said::Node),
            ("failed", why) => Some(Said::Failed(why.to_string())),
            ("closed", "") => Some(Said::Closed),
            _ => None,
        }
    }
}

/// The app's side of the process. Dropping it ends the process, and the monitor goes.
pub struct Holder {
    child: Child,
}

impl Holder {
    /// Starts the process. `told` gets what it says, and `None` once when it ended.
    pub fn start(
        name: &str,
        description: &str,
        width: u32,
        height: u32,
        told: impl Fn(Option<Said>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let mut command = Command::new(program()?);
        command
            .arg(ARG)
            .args([name, description, &width.to_string(), &height.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child = tauri_kit::session_end::spawn(&mut command)?;
        let said = child.stdout.take();
        let holder = Self { child };
        std::thread::Builder::new()
            .name("pinohub-monitor".into())
            .spawn(move || {
                for line in said.into_iter().flat_map(|out| BufReader::new(out).lines()) {
                    let Ok(line) = line else { break };
                    if let Some(said) = Said::parse(&line) {
                        told(Some(said));
                    }
                }
                told(None);
            })?;
        Ok(holder)
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let until = Instant::now() + END;
        while matches!(self.child.try_wait(), Ok(None)) {
            if Instant::now() >= until {
                let _ = self.child.kill();
                let _ = self.child.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// This program's file. After an update replaced it, Linux calls the running one "… (deleted)"; the new one is at the
/// old path.
fn program() -> std::io::Result<PathBuf> {
    let path = std::env::current_exe()?;
    Ok(
        match path.to_str().and_then(|p| p.strip_suffix(" (deleted)")) {
            Some(replaced) => PathBuf::from(replaced),
            None => path,
        },
    )
}

/// Runs the process of a monitor, when this is one; its exit code. Called before anything else of the app.
pub fn process() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()?.to_str() != Some(ARG) {
        return None;
    }
    let args: Vec<String> = args.map(|a| a.to_string_lossy().into_owned()).collect();
    let [name, description, width, height] = args.as_slice() else {
        return Some(2);
    };
    let (Ok(width), Ok(height)) = (width.parse(), height.parse()) else {
        return Some(2);
    };
    Some(match hold(name, description, width, height) {
        Ok(()) => 0,
        Err(why) => {
            say(&Said::Failed(why));
            1
        }
    })
}

fn say(said: &Said) {
    // The app may be gone, and its end of the pipe with it
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", said.line()).and_then(|()| out.flush());
}

/// Whether the stream is over.
#[derive(Default)]
struct State {
    over: bool,
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZkdeScreencastStreamUnstableV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZkdeScreencastStreamUnstableV1,
        event: zkde_screencast_stream_unstable_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zkde_screencast_stream_unstable_v1::Event::Created { node } => say(&Said::Node(node)),
            zkde_screencast_stream_unstable_v1::Event::Failed { error } => {
                say(&Said::Failed(error));
                state.over = true;
            }
            zkde_screencast_stream_unstable_v1::Event::Closed => {
                say(&Said::Closed);
                state.over = true;
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore ZkdeScreencastUnstableV1);

/// Makes the monitor and keeps it until the standard input ends or KWin ends the stream.
fn hold(name: &str, description: &str, width: i32, height: i32) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| format!("KDE に接続できません（{e}）");
    let connection = Connection::connect_to_env().map_err(|e| failed(&e))?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection).map_err(|e| failed(&e))?;
    let qh = queue.handle();
    let screencast: ZkdeScreencastUnstableV1 = globals
        .bind(&qh, SCREENCAST_SINCE..=4, ())
        .map_err(|e| failed(&e))?;
    let stream = if screencast.version() >= 4 {
        screencast.stream_virtual_output_with_description(
            name.to_string(),
            description.to_string(),
            width,
            height,
            1.0,
            POINTER_EMBEDDED,
            &qh,
            (),
        )
    } else {
        screencast.stream_virtual_output(
            name.to_string(),
            width,
            height,
            1.0,
            POINTER_EMBEDDED,
            &qh,
            (),
        )
    };
    connection.flush().map_err(|e| failed(&e))?;
    let closing = connection.clone();
    std::thread::spawn(move || {
        let mut input = std::io::stdin();
        let mut buffer = [0; 64];
        while matches!(input.read(&mut buffer), Ok(n) if n > 0) {}
        stream.close();
        let _ = closing.flush();
        std::process::exit(0);
    });
    let mut state = State::default();
    while !state.over {
        queue
            .blocking_dispatch(&mut state)
            .map_err(|e| failed(&e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_process_says_is_read_back() {
        for said in [
            Said::Node(57),
            Said::Failed("Could not find output".to_string()),
            Said::Closed,
        ] {
            assert_eq!(Said::parse(&said.line()), Some(said));
        }
        assert_eq!(Said::parse("node x"), None);
        assert_eq!(Said::parse("Gtk-WARNING: something"), None);
    }
}
