//! The connection to one target: TLS over the tailnet, a line each way (wire.rs). It ends and says why when it
//! breaks or the other side stops answering; the caller starts it again.

use super::tls::{self, Identity};
use super::wire::{self, FromTarget, TargetState, PORT};
use crate::tunnel::Route;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::TlsConnector;

const CONNECT: Duration = Duration::from_secs(10);
/// While the input is over there, a ping each second, and gone after 3 without a word: the input must come back
/// soon. Otherwise rarely, which lets a phone sleep.
const ACTIVE: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(3));
const IDLE: (Duration, Duration) = (Duration::from_secs(20), Duration::from_secs(50));

const NO_ANSWER: &str = "相手の応答がありません";

#[derive(Debug, PartialEq)]
pub enum Event {
    Connected,
    State(TargetState),
    Back,
    /// The target does not have this device's certificate.
    Unapproved,
    Closed(String),
}

enum Command {
    Line(String),
    Active(bool),
}

/// The connection while it is held. Dropped, it is closed.
pub struct Conn {
    commands: mpsc::UnboundedSender<Command>,
    task: tauri::async_runtime::JoinHandle<()>,
}

impl Conn {
    pub fn send(&self, line: String) {
        let _ = self.commands.send(Command::Line(line));
    }

    /// Whether the input is over there now.
    pub fn set_active(&self, active: bool) {
        let _ = self.commands.send(Command::Active(active));
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// `reach` finds the address at the time of connecting: the node may have moved, or stopped being the user's.
pub fn connect<F>(
    reach: F,
    me: Identity,
    theirs: Vec<u8>,
    events: impl Fn(Event) + Send + Sync + 'static,
) -> Conn
where
    F: std::future::Future<Output = Result<(IpAddr, Route), String>> + Send + 'static,
{
    let (commands, queued) = mpsc::unbounded_channel();
    let task = tauri::async_runtime::spawn(async move {
        let why = match open(reach, &me, &theirs).await {
            Ok(stream) => {
                events(Event::Connected);
                talk(stream, queued, &events).await
            }
            Err(why) => why,
        };
        events(Event::Closed(why));
    });
    Conn { commands, task }
}

trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

async fn open<F>(reach: F, me: &Identity, theirs: &[u8]) -> Result<Box<dyn Stream>, String>
where
    F: std::future::Future<Output = Result<(IpAddr, Route), String>>,
{
    let (ip, route) = reach.await?;
    let connect = async {
        let tcp: Box<dyn Stream> = match route {
            Route::Direct => {
                let tcp = TcpStream::connect((ip, PORT))
                    .await
                    .map_err(|e| e.to_string())?;
                let _ = tcp.set_nodelay(true);
                Box::new(tcp)
            }
            Route::Proxy(port) => {
                let proxy = TcpStream::connect(("127.0.0.1", port))
                    .await
                    .map_err(|e| e.to_string())?;
                let _ = proxy.set_nodelay(true);
                Box::new(
                    tokio_socks::tcp::Socks5Stream::connect_with_socket(proxy, (ip, PORT))
                        .await
                        .map_err(|e| e.to_string())?,
                )
            }
            Route::Waiting(why) => return Err(why),
        };
        let connector = TlsConnector::from(Arc::new(tls::client(me, theirs)?));
        let name = ServerName::try_from(tls::NAME).map_err(|e| e.to_string())?;
        let stream = connector
            .connect(name, tcp)
            .await
            .map_err(|e| e.to_string())?;
        Ok::<Box<dyn Stream>, String>(Box::new(stream))
    };
    tokio::time::timeout(CONNECT, connect)
        .await
        .map_err(|_| NO_ANSWER.to_owned())?
}

/// Until the connection ends; the reason.
async fn talk(
    stream: Box<dyn Stream>,
    mut queued: mpsc::UnboundedReceiver<Command>,
    events: &(impl Fn(Event) + Send + Sync),
) -> String {
    let (read, mut write) = tokio::io::split(stream);
    let mut lines = BufReader::new(read).lines();
    let mut tick = tokio::time::interval(ACTIVE.0);
    let mut active = false;
    let mut heard = Instant::now();
    let mut pinged = Instant::now();
    let mut out = String::new();
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let line = match line {
                    Ok(Some(line)) => line,
                    Ok(None) => return "相手が接続を閉じました".into(),
                    Err(e) => return e.to_string(),
                };
                heard = Instant::now();
                match wire::from_target(&line) {
                    FromTarget::State(state) => events(Event::State(state)),
                    FromTarget::Back => events(Event::Back),
                    FromTarget::Unapproved => events(Event::Unapproved),
                    FromTarget::Pong | FromTarget::Unknown => {}
                }
            }
            command = queued.recv() => {
                // What has queued up goes in one write: a fast mouse sends a thousand lines a second
                let mut next = command;
                loop {
                    match next {
                        None => return String::new(),
                        Some(Command::Line(line)) => {
                            out.push_str(&line);
                            out.push('\n');
                        }
                        Some(Command::Active(now)) => {
                            if now && !active {
                                // The wait for an answer starts now, not at the last idle one
                                heard = Instant::now();
                            }
                            active = now;
                        }
                    }
                    match queued.try_recv() {
                        Ok(command) => next = Some(command),
                        Err(_) => break,
                    }
                }
            }
            _ = tick.tick() => {
                let (every, gone) = if active { ACTIVE } else { IDLE };
                if heard.elapsed() > gone {
                    return NO_ANSWER.into();
                }
                if pinged.elapsed() >= every {
                    pinged = Instant::now();
                    out.push_str("ping\n");
                }
            }
        }
        if !out.is_empty() {
            let written = tokio::time::timeout(ACTIVE.1, async {
                write.write_all(out.as_bytes()).await?;
                write.flush().await
            })
            .await;
            match written {
                Ok(Ok(())) => out.clear(),
                Ok(Err(e)) => return e.to_string(),
                Err(_) => return NO_ANSWER.into(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn next(events: &mut mpsc::UnboundedReceiver<Event>) -> Event {
        tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("an event")
            .expect("an event")
    }

    #[tokio::test]
    async fn lines_go_both_ways() {
        let (near, far) = tokio::io::duplex(16 * 1024);
        let (tell, mut events) = mpsc::unbounded_channel();
        let (commands, queued) = mpsc::unbounded_channel();
        let talking = tokio::spawn(async move {
            let events = move |event| {
                let _ = tell.send(event);
            };
            talk(Box::new(near), queued, &events).await
        });
        let (read, mut write) = tokio::io::split(far);
        let mut lines = BufReader::new(read).lines();
        commands.send(Command::Active(true)).ok().unwrap();
        commands
            .send(Command::Line("enter left".into()))
            .ok()
            .unwrap();
        // A ping may come first
        loop {
            let line = lines.next_line().await.unwrap().unwrap();
            if line != "ping" {
                assert_eq!(line, "enter left");
                break;
            }
        }
        write.write_all(b"state ok\nback\n").await.unwrap();
        assert_eq!(next(&mut events).await, Event::State(TargetState::Ok));
        assert_eq!(next(&mut events).await, Event::Back);
        // Nothing more is said: gone
        let why = tokio::time::timeout(Duration::from_secs(10), talking)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(why, NO_ANSWER);
    }
}
