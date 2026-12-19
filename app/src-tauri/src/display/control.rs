//! The line the device uses to ask this PC to make it the extra screen, and to hear how far the PC has come (the
//! device's end is `display/DisplayControl.kt`). The PC listens on 127.0.0.1 on a port of its own, and `adb reverse`
//! makes it reachable on the device while the cable is in ([`super::offer`]).
//!
//! Lines, tab separated, one per line:
//!
//! - device -> PC `start <scale> <fps>`, `cancel`
//! - PC -> device `state <off|preparing|running|error> <progress 0..100> <message>` when it changed, and `ping` when
//!   nothing was said for a moment (the device takes a silent line for gone)

use super::options::Options;
use super::{one_line, Display, Status};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Start(Options),
    Cancel,
}

pub fn parse_command(line: &str) -> Option<Command> {
    let mut words = line.trim_end().split('\t');
    match words.next()? {
        "start" => {
            let scale = words.next()?.parse().ok()?;
            let fps = words.next()?.parse().ok()?;
            Some(Command::Start(Options { scale, fps }))
        }
        "cancel" => Some(Command::Cancel),
        _ => None,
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
pub fn start(display: Display) -> Option<u16> {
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
                    let display = display.clone();
                    tokio::spawn(async move {
                        let _ = serve(stream, display).await;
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

async fn serve(stream: TcpStream, display: Display) -> std::io::Result<()> {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    let mut look = tokio::time::interval(LOOK);
    let mut told: Option<Status> = None;
    let mut quiet = 0u32;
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
                    None => {}
                }
            }
            _ = look.tick() => {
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
        assert_eq!(
            parse_command("start\t75\t30\n"),
            Some(Command::Start(Options { scale: 75, fps: 30 }))
        );
        assert_eq!(parse_command("cancel\r\n"), Some(Command::Cancel));
        assert_eq!(parse_command("start\t75"), None);
        assert_eq!(parse_command("start\tmany\t30"), None);
        assert_eq!(parse_command("ping"), None);
        assert_eq!(parse_command(""), None);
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
