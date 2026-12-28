//! The line the device uses to ask this PC to make it the extra screen, and to hear how far the PC has come (the
//! device's end is `display/DisplayControl.kt`). The PC listens on 127.0.0.1 on a port of its own, and `adb reverse`
//! makes it reachable on the device while the cable is in ([`super::offer`]).
//!
//! Lines, tab separated, one per line:
//!
//! - device -> PC `start <scale> <hz> hz` (hz 0: none chosen), `cancel`, `who <address,address...>` (its addresses on the tailnet)
//! - PC -> device `state <off|preparing|running|error> <progress 0..100> <message>` when it changed, `who <address>`
//!   (this PC's address on the tailnet), and `ping` when nothing was said for a moment (the device takes a silent
//!   line for gone)
//!
//! `who` is how each end knows which device of the tailnet is the one on the cable: the lists of devices show the
//! button for an extra screen on that device only.

use super::options::Options;
use super::{one_line, Display, Status};
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

/// This PC's addresses on the tailnet (none while it is not known).
pub type Own = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Start(Options),
    Cancel,
    Who(Vec<String>),
}

/// How many addresses of a device are taken (a device has two or three).
const MAX_ADDRESSES: usize = 8;

pub fn parse_command(line: &str) -> Option<Command> {
    let mut words = line.trim_end().split('\t');
    match words.next()? {
        "start" => {
            let scale = words.next()?.parse().ok()?;
            let rate: u32 = words.next()?.parse().ok()?;
            let hz = match words.next() {
                Some("hz") => (rate > 0).then_some(rate),
                // A device from before says pictures a second, 60 whether or not it was chosen: only 30 says what
                // was wanted, the lighter choice
                _ => (rate == 30).then_some(super::options::PLAIN),
            };
            Some(Command::Start(Options { scale, hz }))
        }
        "cancel" => Some(Command::Cancel),
        "who" => Some(Command::Who(
            words
                .next()?
                .split(',')
                .map(str::trim)
                .filter(|a| a.parse::<IpAddr>().is_ok())
                .take(MAX_ADDRESSES)
                .map(str::to_string)
                .collect(),
        )),
        _ => None,
    }
}

/// What the device is told of this PC.
pub fn who_line(addresses: &[String]) -> String {
    format!("who\t{}\n", addresses.join(","))
}

/// The addresses, on the tailnet, of the devices whose line to this PC is there now: each of them is on the cable.
#[derive(Clone, Default)]
pub struct Joined {
    lines: Arc<Mutex<BTreeMap<u64, Vec<String>>>>,
}

impl Joined {
    /// A line came; it counts until the guard is dropped.
    fn open(&self) -> Line {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        Line {
            id,
            lines: self.lines.clone(),
        }
    }

    pub fn addresses(&self) -> Vec<String> {
        let lines = self.lines.lock().unwrap();
        let mut all: Vec<String> = lines.values().flatten().cloned().collect();
        all.sort();
        all.dedup();
        all
    }
}

struct Line {
    id: u64,
    lines: Arc<Mutex<BTreeMap<u64, Vec<String>>>>,
}

impl Line {
    fn set(&self, addresses: Vec<String>) {
        self.lines.lock().unwrap().insert(self.id, addresses);
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.lines.lock().unwrap().remove(&self.id);
    }
}

/// What the device is told of the use.
pub fn state_line(status: &Status) -> String {
    let message = one_line(&status.message).replace(['\t', '\r', '\n'], " ");
    format!(
        "state\t{}\t{}\t{}\n",
        status.state, status.progress, message
    )
}

/// Starts to listen; the port, or none when there is no port to take.
pub fn start(display: Display, own: Own) -> Option<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
    listener.set_nonblocking(true).ok()?;
    let port = listener.local_addr().ok()?.port();
    tauri::async_runtime::spawn(async move {
        let Ok(listener) = TcpListener::from_std(listener) else {
            return;
        };
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let (display, own) = (display.clone(), own.clone());
                    tokio::spawn(async move {
                        let _ = serve(stream, display, own).await;
                    });
                }
                Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
    });
    Some(port)
}

/// How often the state is looked at, and how many looks without a word make a ping.
const LOOK: Duration = Duration::from_millis(300);
const LOOKS_PER_PING: u32 = 6;

async fn serve(stream: TcpStream, display: Display, own: Own) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    let mut look = tokio::time::interval(LOOK);
    let mut told: Option<Status> = None;
    let mut quiet = 0u32;
    // What the device said of itself counts while this line is there
    let on_cable = display.joined().open();
    // This PC's own addresses: told at first, and again when they change (looked at as often as a ping is due)
    let mut told_own: Vec<String> = Vec::new();
    let mut looks = LOOKS_PER_PING;
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line? else { return Ok(()) };
                match parse_command(&line) {
                    Some(Command::Start(options)) => {
                        if let Err(why) = display.start_with(options) {
                            super::log::line(&format!("the device asked to start: {why}"));
                        }
                    }
                    Some(Command::Cancel) => {
                        super::log::line("the device asked to stop");
                        display.stop();
                    }
                    Some(Command::Who(addresses)) => on_cable.set(addresses),
                    None => {}
                }
            }
            _ = look.tick() => {
                looks += 1;
                if looks >= LOOKS_PER_PING {
                    looks = 0;
                    let now = own();
                    if !now.is_empty() && now != told_own {
                        write.write_all(who_line(&now).as_bytes()).await?;
                        told_own = now;
                        quiet = 0;
                    }
                }
                let status = display.status();
                if told.as_ref() != Some(&status) {
                    write.write_all(state_line(&status).as_bytes()).await?;
                    told = Some(status);
                    quiet = 0;
                } else {
                    quiet += 1;
                    if quiet >= LOOKS_PER_PING {
                        write.write_all(b"ping\n").await?;
                        quiet = 0;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_starts_with_its_choices_or_cancels() {
        let start = |line: &str, hz| {
            assert_eq!(
                parse_command(line),
                Some(Command::Start(Options { scale: 75, hz }))
            );
        };
        start("start\t75\t120\thz\n", Some(120));
        start("start\t75\t60\thz\n", Some(60));
        start("start\t75\t0\thz\n", None);
        // A device from before
        start("start\t75\t60\n", None);
        start("start\t75\t30\n", Some(60));
        assert_eq!(parse_command("cancel\r\n"), Some(Command::Cancel));
        assert_eq!(parse_command("start\t75"), None);
        assert_eq!(parse_command("start\tmany\t30"), None);
        assert_eq!(parse_command("ping"), None);
        assert_eq!(parse_command(""), None);
    }

    #[test]
    fn a_device_says_its_addresses_and_only_addresses_count() {
        assert_eq!(
            parse_command("who\t100.101.102.103,fd7a:115c::1\n"),
            Some(Command::Who(vec![
                "100.101.102.103".to_string(),
                "fd7a:115c::1".to_string()
            ]))
        );
        assert_eq!(
            parse_command("who\tnot an address, 100.1.1.1"),
            Some(Command::Who(vec!["100.1.1.1".to_string()]))
        );
        assert_eq!(parse_command("who"), None);
        assert_eq!(
            who_line(&["100.1.1.1".to_string(), "fd7a::1".to_string()]),
            "who\t100.1.1.1,fd7a::1\n"
        );
    }

    #[test]
    fn a_device_counts_while_its_line_is_there() {
        let joined = Joined::default();
        assert!(joined.addresses().is_empty());
        let first = joined.open();
        let second = joined.open();
        // A line that has not said who it is has no address
        assert!(joined.addresses().is_empty());
        first.set(vec!["100.1.1.1".to_string()]);
        second.set(vec!["100.1.1.1".to_string(), "100.2.2.2".to_string()]);
        assert_eq!(joined.addresses(), vec!["100.1.1.1", "100.2.2.2"]);
        drop(second);
        assert_eq!(joined.addresses(), vec!["100.1.1.1"]);
        drop(first);
        assert!(joined.addresses().is_empty());
    }

    #[test]
    fn the_state_is_one_line_of_four_words() {
        let mut status = Status::new("preparing", "ffmpeg を\tダウンロード中\n12%");
        status.progress = 42;
        assert_eq!(
            state_line(&status),
            "state\tpreparing\t42\tffmpeg を ダウンロード中\n"
        );
        assert_eq!(state_line(&Status::new("off", "")), "state\toff\t0\t\n");
    }
}
