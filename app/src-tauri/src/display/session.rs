//! One use of the extra screen, from the start to the end. The steps:
//!
//! 1. adb (taken when it is not there), the device on USB, the size of its screen
//! 2. what the OS needs for the screen (`host`: programs, the driver) and the virtual monitor of that size
//! 3. a port on this PC that the device reaches through `adb reverse`, and its screen, started with `am start`;
//!    the monitor has the shape the screen says it is held in
//! 4. the monitor's picture goes to the device (`host::Capture`), the touches and the pen come back as input
//!    (`host::Input`)
//!
//! When the user asks for a diagnosis, the measurement of the delay (Windows) takes the place of step 4 for its time.
//!
//! When the device turns, it says so: the monitor takes the other shape and the capture starts again.
//! When another app comes in front on the device, it says so: the capture stops, the monitor and the connection
//! stay, and the capture starts again when the screen is shown.
//!
//! Whatever was set up is undone when it ends, however it ends, even when the future is dropped to stop it (`Undo`,
//! and the capture's own drop).

use super::adb::{Adb, Device};
use super::delay::{self, PenDelay, PictureDelay};
use super::host::{Closer, Ended, Host};
use super::measure::{self, DeviceReport, DrawTouch, Exchange};
use super::options::Options;
use super::protocol::{self, PenAction};
use super::settle::{Flush, Settle};
use super::{encoder, tools, vdd, Asking, Diagnosed, Update};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

pub type Report = Arc<dyn Fn(Update) + Send + Sync>;

/// How many times in a row the capture is made again when it ends after it had started.
const RECOVERIES: u32 = 3;

/// A capture that ran this long was well: what ends the next one is the first of a row again.
const STEADY: Duration = Duration::from_secs(30);

/// How the use ended, when it did not fail: the device went away (the cable, or its screen was closed).
pub struct DeviceLeft;

/// What is undone at the end.
struct Undo {
    reverse: Option<(Adb, String, u16)>,
    monitor: Option<Closer>,
}

/// How many uses are being undone now: the next use waits for them, so that it does not find its monitor taken
/// away by the end of the one before.
static UNDOING: AtomicUsize = AtomicUsize::new(0);

/// Blocks until what the uses before set up is undone (at most a while: the undoing is limited too).
fn wait_until_undone() {
    let until = Instant::now() + Duration::from_secs(20);
    while UNDOING.load(Ordering::SeqCst) > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Drop for Undo {
    fn drop(&mut self) {
        let reverse = self.reverse.take();
        let monitor = self.monitor.take();
        if reverse.is_none() && monitor.is_none() {
            return;
        }
        // On a thread of its own: adb is told to take the forward away, and when its server does not answer that
        // takes seconds. The use is over now, and the screen must say so at once.
        UNDOING.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            // The desktop is watched through the end: taking the monitor away is what froze it once
            let _watch = super::desktop::hold();
            let start = Instant::now();
            if let Some(close) = monitor {
                close();
            }
            if let Some((adb, serial, port)) = reverse {
                super::desktop::step("adb reverse --remove");
                adb.remove_reverse(&serial, port);
            }
            super::desktop::step("the end is over");
            super::log::line(&format!(
                "the end is over in {:.1} s",
                start.elapsed().as_secs_f32()
            ));
            UNDOING.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

/// Ends a task when it is dropped (the use is over, however it ended).
struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The writing half of the connection to the device. The ping and the picture take turns to write.
///
/// A device that stops reading (it hangs, or its screen went away without the connection ending) leaves a write
/// waiting for good: the use's loop would wait with it, and the check for silence would not come. A write that has
/// not gone in [protocol::SILENCE] fails, and the connection is marked as stalled: the loop ends the use.
#[derive(Clone)]
pub(super) struct Writer(
    Arc<tokio::sync::Mutex<tokio::net::tcp::OwnedWriteHalf>>,
    Arc<AtomicBool>,
);

impl Writer {
    fn new(half: tokio::net::tcp::OwnedWriteHalf) -> Self {
        Self(
            Arc::new(tokio::sync::Mutex::new(half)),
            Arc::new(AtomicBool::new(false)),
        )
    }

    pub(super) async fn write_all(&self, bytes: &[u8]) -> std::io::Result<()> {
        let write = async { self.0.lock().await.write_all(bytes).await };
        match tokio::time::timeout(protocol::SILENCE, write).await {
            Ok(result) => result,
            Err(_) => {
                self.1.store(true, Ordering::Relaxed);
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "the device does not take what is sent",
                ))
            }
        }
    }

    /// A write did not go in for [protocol::SILENCE].
    pub(super) fn stalled(&self) -> bool {
        self.1.load(Ordering::Relaxed)
    }
}

pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())
}

/// What the measurement of the delay is given by the use (`host::Host::measure`).
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) struct Measure<'a> {
    pub fps: u32,
    /// The monitor's mode as the use has it (60 Hz, the way up the device is held).
    pub mode: vdd::Mode,
    pub writer: &'a Writer,
    pub sayings: &'a mut tokio::sync::mpsc::UnboundedReceiver<Said>,
    /// Whether the user's touches are given to the PC (the test's taps always are).
    pub open: &'a AtomicBool,
    pub epoch: Instant,
    /// When the device was last heard, in milliseconds after `epoch`.
    pub heard: &'a AtomicU64,
    /// The task that reads from the device.
    pub reading: tokio::task::AbortHandle,
    /// The user stopped it.
    pub cancel: &'a AtomicBool,
}

pub(super) struct Measured {
    pub outcome: Diagnosed,
    /// The device turned or hid its screen, which ended the measurement (or turned it before the start): the use
    /// is to act on it.
    pub saying: Option<Said>,
}

/// When nothing is listed, adb's server is started again after this long: a server that has run for long may not
/// list a device that is there. A server that is new takes seconds to see the device.
const RESTART_EMPTY_AFTER: Duration = Duration::from_secs(4);
/// A device that stays `offline` (adb has it, the device does not answer) gets the same, after this long.
const RESTART_OFFLINE_AFTER: Duration = Duration::from_secs(10);
/// How long it is waited for a device that is not listed at all, after the restart.
const WAIT_NOT_LISTED: Duration = Duration::from_secs(15);
/// How long for one that is listed and not ready (`offline`, `authorizing`).
const WAIT_NOT_READY: Duration = Duration::from_secs(25);
/// How long for the user to allow USB debugging on the device.
const WAIT_ALLOW: Duration = Duration::from_secs(40);
/// How long adb may fail to answer before it is given up.
const GIVE_UP_ADB: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Use(Device),
    Wait,
    Restart,
    GiveUp,
}

/// What to do about the devices that adb lists now, `waited` after the start.
fn next_step(devices: &[Device], waited: Duration, restarted: bool) -> Next {
    if let Some(ready) = devices.iter().find(|d| d.state == "device") {
        return Next::Use(ready.clone());
    }
    if devices.is_empty() {
        return if !restarted && waited >= RESTART_EMPTY_AFTER {
            Next::Restart
        } else if waited >= WAIT_NOT_LISTED {
            Next::GiveUp
        } else {
            Next::Wait
        };
    }
    if devices.iter().any(|d| d.state == "unauthorized") {
        return if waited >= WAIT_ALLOW {
            Next::GiveUp
        } else {
            Next::Wait
        };
    }
    if !restarted && waited >= RESTART_OFFLINE_AFTER && devices.iter().all(|d| d.state == "offline")
    {
        return Next::Restart;
    }
    if waited >= WAIT_NOT_READY {
        Next::GiveUp
    } else {
        Next::Wait
    }
}

/// The device to use: the one on USB that has allowed this PC. It waits for the allowance and for a device that
/// is not ready yet, and starts adb's server again once when it lists no device.
async fn pick_device(adb: &Adb, report: &Report) -> Result<Device, String> {
    let start = Instant::now();
    // What the waits count from: the start, and again when adb's server was ended
    let mut since = start;
    let (mut asked, mut seen, mut restarted) = (false, false, false);
    loop {
        let adb_now = adb.clone();
        let devices = match blocking(move || adb_now.devices()).await? {
            Ok(devices) => devices,
            Err(why) => {
                // adb did not answer (its server was ended, and the next command starts a new one), or it did not run
                if start.elapsed() >= GIVE_UP_ADB {
                    return Err(why);
                }
                super::log::line(&format!("adb: {why}"));
                report(Update::Step("adb を準備中".to_string()));
                (since, restarted) = (Instant::now(), true);
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        seen |= !devices.is_empty();
        if !asked && devices.iter().any(|d| d.state == "unauthorized") {
            asked = true;
            report(Update::Step(
                "デバイスで USB デバッグを許可してください".to_string(),
            ));
        }
        match next_step(&devices, since.elapsed(), restarted) {
            Next::Use(device) => return Ok(device),
            Next::Restart => {
                restarted = true;
                super::log::line(&format!(
                    "adb lists no ready device ({} listed): its server is started again",
                    devices.len()
                ));
                report(Update::Step("adb を準備中".to_string()));
                let adb_now = adb.clone();
                blocking(move || adb_now.kill_server()).await?;
            }
            Next::Wait => {}
            Next::GiveUp => break,
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Err(if asked {
        "デバイスが USB デバッグを許可していません"
    } else if seen {
        "デバイスが応答しません"
    } else {
        "USB デバッグを有効にした Android デバイスが見つかりません"
    }
    .to_string())
}

/// One use. `asking`: the user's asking for a diagnosis while it goes.
pub async fn run(report: Report, asking: Arc<Asking>) -> Result<DeviceLeft, String> {
    let adb = |progress: Box<dyn Fn(u8) + Send + Sync>| async move {
        Ok(Adb::new(&tools::ensure_adb(progress).await?))
    };
    run_with(report, asking, adb).await
}

/// [run], with the adb that `make_adb` gives (told how far the download has come).
pub(super) async fn run_with<F, Fut>(
    report: Report,
    asking: Arc<Asking>,
    make_adb: F,
) -> Result<DeviceLeft, String>
where
    F: FnOnce(Box<dyn Fn(u8) + Send + Sync>) -> Fut,
    Fut: std::future::Future<Output = Result<Adb, String>>,
{
    // The desktop is watched from the start to a minute after the end (`desktop.rs`)
    let _watch = super::desktop::hold();
    super::desktop::step("preparing");
    let step = |text: &str| report(Update::Step(text.to_string()));
    let progress = |percent: u8| report(Update::Progress(percent));
    // A download fills the part of the bar from `from` to `to`
    let downloading = |what: &'static str, from: u8, to: u8| {
        let report = report.clone();
        move |percent: u8| {
            report(Update::Step(format!("{what} をダウンロード中 {percent}%")));
            let filled = u32::from(to - from) * u32::from(percent.min(100)) / 100;
            report(Update::Progress(from + filled as u8));
        }
    };

    step("adb を準備中");
    progress(2);
    let adb = make_adb(Box::new(downloading("adb", 2, 10))).await?;
    progress(10);
    let device = pick_device(&adb, &report).await?;
    progress(24);
    let serial = device.serial.clone();
    let screen = {
        let (adb, serial) = (adb.clone(), serial.clone());
        // The screen is on before it is asked: the way up it is held in is the one of its lock screen otherwise
        blocking(move || {
            adb.wake(&serial);
            adb.screen(&serial)
        })
        .await??
    };
    let options = Options::read();
    // The shape the device has now; the way up its screen opens in may be the other (the user's setting)
    let base = vdd::Mode {
        hz: options.rate(screen.hz),
        ..vdd::fit_mode(screen.size, options.scale)
    };
    super::log::line(&format!(
        "start: {} ({}), screen {}x{} now, up to {} Hz, {}% at {} Hz, monitor {}x{}",
        device.name(),
        serial,
        screen.size.0,
        screen.size.1,
        screen
            .hz
            .map_or_else(|| "?".to_string(), |hz| hz.to_string()),
        options.scale,
        base.hz,
        base.width,
        base.height
    ));

    let mut host = Host::prepare(&report).await?;

    step("仮想モニターを作成中");
    // The end of a use before this one may be going on: its taking the monitor away must be over first
    blocking(wait_until_undone).await?;
    let mut undo = Undo {
        reverse: None,
        monitor: Some(host.closer()),
    };
    let base = host.open(base, &device).await?;
    // The Hz the monitor took: the pictures are sent at most as often, and the device's screen is asked for it
    let fps = base.hz;
    progress(82);

    // The device reaches this port through adb. 127.0.0.1 only: nothing else on the network can.
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| format!("接続を待ち受けできません（{e}）"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    {
        let (adb, serial) = (adb.clone(), serial.clone());
        blocking(move || adb.reverse(&serial, port)).await??;
    }
    undo.reverse = Some((adb.clone(), serial.clone(), port));

    step("デバイスに接続中");
    progress(86);
    {
        let (adb, serial) = (adb.clone(), serial.clone());
        blocking(move || adb.start_screen(&serial, port)).await??;
    }
    let socket = match tokio::time::timeout(Duration::from_secs(20), listener.accept()).await {
        Ok(Ok((socket, _))) => socket,
        Ok(Err(e)) => return Err(format!("接続できません（{e}）")),
        Err(_) => return Err("デバイスが応答しません".to_string()),
    };
    let _ = socket.set_nodelay(true);
    let (mut reader, writer) = socket.into_split();
    let writer = Writer::new(writer);
    let hello =
        match tokio::time::timeout(Duration::from_secs(5), protocol::read_frame(&mut reader)).await
        {
            Ok(Ok(Some((protocol::HELLO, payload)))) => protocol::parse_hello(&payload),
            _ => None,
        };
    // A diagnosis needs a device that can be measured
    let measures = hello.is_some_and(|hello| hello.measures);
    let landscape = match hello {
        Some(hello) if hello.version == protocol::VERSION => hello.landscape,
        Some(_) => return Err("デバイスの Pinohub を更新してください".to_string()),
        None => return Err("デバイスが応答しません".to_string()),
    };
    // A ping every now and then, from the first word on: the device ends the use when it hears nothing
    let _stop_pinging = AbortOnDrop(
        tokio::spawn({
            let writer = writer.clone();
            async move {
                let mut tick = tokio::time::interval(protocol::PING_EVERY);
                loop {
                    tick.tick().await;
                    if writer.write_all(&protocol::ping()).await.is_err() {
                        break;
                    }
                }
            }
        })
        .abort_handle(),
    );
    // What the device last said, in milliseconds after `epoch`
    let epoch = Instant::now();
    let heard = Arc::new(AtomicU64::new(0));
    progress(92);
    // The monitor has the shape the device is held in now
    let mut mode = vdd::shaped(base, landscape);
    super::log::line(&format!(
        "hello: landscape={landscape}, monitor {}x{}",
        mode.width, mode.height
    ));
    if mode != base {
        host.turn(mode).await?;
    }
    let input = host.input().await?;
    // The device turning and hiding come along with the touches, and are for the loop below to act on; what it says
    // for a measurement too
    let (said, mut sayings) = tokio::sync::mpsc::unbounded_channel::<Said>();
    // Whether the user's touches are given to the PC (not while the measurement touches by itself)
    let open = Arc::new(AtomicBool::new(true));
    // How many samples of the pen were given to the PC (`settle::Flush`)
    let pen_samples = Arc::new(AtomicU64::new(0));
    let mut touches = tokio::spawn({
        let (input, heard, open, said) = (input.clone(), heard.clone(), open.clone(), said.clone());
        let pen_samples = pen_samples.clone();
        async move {
            let mut received = super::input_log::Received::default();
            loop {
                let frame = protocol::read_frame(&mut reader).await;
                if matches!(frame, Ok(Some(_))) {
                    heard.store(epoch.elapsed().as_millis() as u64, Ordering::Relaxed);
                }
                match frame {
                    Ok(Some((protocol::TOUCH, payload))) => {
                        let recv_us = epoch.elapsed().as_micros() as u64;
                        if let Some(touch) = protocol::parse_touch(&payload) {
                            let times = measure::parse_touch_times(&payload);
                            let test = times.is_some_and(|t| t.tool == measure::TOOL_TAP);
                            if let Some(line) = (!test).then(|| received.touch(&touch)).flatten() {
                                super::log::line(&line);
                            }
                            if test || open.load(Ordering::Relaxed) {
                                input.touch(touch);
                            }
                            if let Some(times) = times {
                                let _ = said.send(Said::Touched(DrawTouch {
                                    times,
                                    recv_us,
                                    action: payload[0],
                                }));
                            }
                        }
                    }
                    Ok(Some((protocol::PEN, payload))) => {
                        if let Some(pen) = protocol::parse_pen(&payload) {
                            if let Some(line) = received.pen(&pen) {
                                super::log::line(&line);
                            }
                            // What ends the pen is taken while the measurement touches by itself too: it must
                            // not stay
                            let ends = matches!(
                                pen.action,
                                PenAction::Up | PenAction::Cancel | PenAction::Leave
                            );
                            if ends || open.load(Ordering::Relaxed) {
                                input.pen(pen);
                                pen_samples.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    Ok(Some((protocol::PONG, payload))) => {
                        let back_us = epoch.elapsed().as_micros() as u64;
                        if let Some(exchange) = measure::parse_pong(&payload, back_us) {
                            let _ = said.send(Said::Pong(exchange));
                        }
                    }
                    Ok(Some((protocol::REPORT, payload))) => {
                        if let Some(report) = measure::parse_report(&payload) {
                            let _ = said.send(Said::Report(report));
                        }
                    }
                    Ok(Some((protocol::INFO, payload))) => {
                        let text = String::from_utf8_lossy(&payload);
                        let text: String = text.chars().take(600).collect();
                        super::log::line(&format!("device: {text}"));
                        let _ = said.send(Said::Info(text));
                    }
                    Ok(Some((protocol::ORIENTATION, payload))) => {
                        if let Some(landscape) = protocol::parse_orientation(&payload) {
                            super::log::line(&format!("the device turned: landscape={landscape}"));
                            let _ = said.send(Said::Turned(landscape));
                        }
                    }
                    Ok(Some((protocol::VISIBILITY, payload))) => {
                        if let Some(visible) = protocol::parse_visibility(&payload) {
                            let _ = said.send(Said::Visible(visible));
                        }
                    }
                    Ok(Some(_)) => {}
                    _ => break,
                }
            }
            // A finger or the pen must not stay down
            input.release();
        }
    });

    let _stop_touches = AbortOnDrop(touches.abort_handle());

    progress(96);
    // What the device was told of the pen
    let mut told_pen = input.takes_pen();
    writer
        .write_all(&protocol::config(
            mode.width as u16,
            mode.height as u16,
            fps as u8,
            told_pen,
        ))
        .await
        .map_err(|e| e.to_string())?;
    let mut capture = match host.capture(mode, fps).await {
        Ok(capture) => capture,
        Err(why) => {
            touches.abort();
            return Err(why);
        }
    };
    report(Update::Running(device.name()));
    super::desktop::step("running");
    let mut silence = tokio::time::interval(Duration::from_secs(1));
    silence.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut sent = Sent {
        settle: Still(Settle::new(
            encoder::bitrate_kbps(mode.width, mode.height, fps),
            fps,
        )),
        flush: Flush::default(),
        delay: PictureDelay::new(Instant::now()),
        logged: Instant::now(),
    };
    // The way the device is held, for when a hidden screen is shown again
    let mut held = landscape;
    let mut recoveries = 0u32;
    let mut since = Instant::now();
    // What came with the start goes first. Its times are not counted: it waited for the start
    send_pictures(&writer, capture.first(), &[], &mut sent).await;
    // None while the screen is hidden on the device: nothing is taken or encoded
    let mut capture = Some(capture);
    loop {
        let due = [
            sent.settle.0.due(),
            sent.flush.due(pen_samples.load(Ordering::Relaxed)),
        ]
        .into_iter()
        .flatten()
        .min();
        tokio::select! {
            read = async {
                match capture.as_mut() {
                    Some(capture) => capture.next().await,
                    None => std::future::pending().await,
                }
            } => {
                match read {
                    Ok(pictures) => {
                        let stamps = capture.as_ref().map_or(&[][..], |c| c.stamps());
                        send_pictures(&writer, pictures, stamps, &mut sent).await;
                    }
                    Err(()) => {
                        let ended = match capture.take() {
                            Some(ended) => ended.ended().await,
                            None => Ended::default(),
                        };
                        if since.elapsed() >= STEADY {
                            recoveries = 0;
                        }
                        if !ended.lost || recoveries >= RECOVERIES {
                            touches.abort();
                            return Err(ended.into_error());
                        }
                        recoveries += 1;
                        super::log::line(&format!(
                            "the capture was lost (again {recoveries}): {}",
                            ended.last_line()
                        ));
                        step("仮想モニターを作成中");
                        match host.capture_again(mode, fps).await {
                            Ok(mut next) => {
                                sent.another_capture();
                                since = Instant::now();
                                report(Update::Running(device.name()));
                                let first = next.first();
                                capture = Some(next);
                                send_pictures(&writer, first, &[], &mut sent).await;
                            }
                            Err(why) => {
                                touches.abort();
                                return Err(why);
                            }
                        }
                    }
                }
            }
            Some(saying) = sayings.recv() => {
                let shown = match saying {
                    // Of a measurement
                    Said::Pong(_) | Said::Report(_) | Said::Touched(_) | Said::Info(_) => continue,
                    Said::Turned(landscape) => {
                        held = landscape;
                        // A hidden screen takes its shape when it is shown; a shape that is there already stays
                        if capture.is_none() || vdd::shaped(base, held) == mode {
                            continue;
                        }
                        false
                    }
                    Said::Visible(false) => {
                        if let Some(hidden) = capture.take() {
                            hidden.stop().await;
                        }
                        sent.settle.0.reset();
                        sent.say(input.pen_delay());
                        super::log::line("the screen is hidden on the device: the capture stops");
                        continue;
                    }
                    Said::Visible(true) | Said::Again => true,
                };
                if let Some(old) = capture.take() {
                    old.stop().await;
                }
                let wanted = vdd::shaped(base, held);
                let next = if wanted != mode {
                    super::log::line(&format!(
                        "the monitor turns: {}x{} -> {}x{}",
                        mode.width, mode.height, wanted.width, wanted.height
                    ));
                    host.turned_capture(wanted, fps).await
                } else {
                    host.capture_again(mode, fps).await
                };
                match next {
                    Ok(mut next) => {
                        super::log::line(if shown {
                            "the capture started again"
                        } else {
                            "the monitor turned"
                        });
                        mode = wanted;
                        host.follow();
                        sent.another_capture();
                        since = Instant::now();
                        told_pen = input.takes_pen();
                        let config = protocol::config(
                            mode.width as u16,
                            mode.height as u16,
                            fps as u8,
                            told_pen,
                        );
                        if writer.write_all(&config).await.is_err() {
                            break;
                        }
                        let first = next.first();
                        capture = Some(next);
                        send_pictures(&writer, first, &[], &mut sent).await;
                    }
                    Err(why) => {
                        super::log::line(&format!("the capture could not start again: {why}"));
                        touches.abort();
                        return Err(why);
                    }
                }
            }
            _ = asking.asked.notified() => {
                // Stopped before it started
                if asking.cancel.load(Ordering::SeqCst) {
                    continue;
                }
                let why_not = if !measures {
                    Some("デバイスの Pinohub を更新してください")
                } else if capture.is_none() {
                    Some("デバイスの画面が表示されていません")
                } else {
                    None
                };
                if let Some(why) = why_not {
                    report(Update::Diagnosis(Diagnosed::Failed(why)));
                } else {
                    if let Some(old) = capture.take() {
                        old.stop().await;
                    }
                    sent.settle.0.reset();
                    // For the diagnosis to hold what the pen did up to now
                    sent.say(input.pen_delay());
                    report(Update::Diagnosis(Diagnosed::Running));
                    super::desktop::step("measuring");
                    let taken = host
                        .measure(Measure {
                            fps,
                            mode,
                            writer: &writer,
                            sayings: &mut sayings,
                            open: &open,
                            epoch,
                            heard: &heard,
                            reading: touches.abort_handle(),
                            cancel: &asking.cancel,
                        })
                        .await;
                    super::desktop::step("running");
                    report(Update::Diagnosis(taken.outcome));
                    // The capture of the use starts again, and then what the device did meanwhile is acted on
                    let _ = said.send(Said::Again);
                    if let Some(saying) = taken.saying {
                        let _ = said.send(saying);
                    }
                }
                if asking.own_use.load(Ordering::SeqCst) {
                    super::log::line("the use was made for the diagnosis: it ends");
                    break;
                }
            }
            _ = tokio::time::sleep_until(due.unwrap_or_else(Instant::now).into()), if due.is_some() => {
                if sent.settle.0.fire(Instant::now()) {
                    if let Some(capture) = &capture {
                        capture.sharpen();
                    }
                }
                if sent.flush.fire(Instant::now(), pen_samples.load(Ordering::Relaxed)) {
                    if let Some(capture) = &capture {
                        capture.flush();
                    }
                }
            }
            _ = silence.tick() => {
                if sent.logged.elapsed() >= delay::EVERY {
                    sent.say(input.pen_delay());
                }
                // The pen was allowed while the use goes (Linux): the device is told with a new picture
                if capture.is_some() && input.takes_pen() != told_pen {
                    told_pen = input.takes_pen();
                    let _ = said.send(Said::Again);
                }
                let quiet = (epoch.elapsed().as_millis() as u64)
                    .saturating_sub(heard.load(Ordering::Relaxed));
                if quiet > protocol::SILENCE.as_millis() as u64 || writer.stalled() {
                    let screen = if capture.is_none() { " (its screen was hidden)" } else { "" };
                    super::log::line(&if writer.stalled() {
                        format!("the device has not taken what was sent for {} s (heard {quiet} ms ago){screen}", protocol::SILENCE.as_secs())
                    } else {
                        format!("nothing from the device for {quiet} ms{screen}")
                    });
                    if let Some(capture) = capture.take() {
                        capture.stop().await;
                    }
                    return Err("デバイスとの接続が切れました".to_string());
                }
            }
            _ = &mut touches => {
                super::log::line("the device left");
                break;
            }
        }
    }
    sent.say(input.pen_delay());
    super::desktop::step("stopping the capture");
    if let Some(capture) = capture.take() {
        capture.stop().await;
    }
    super::log::line("the capture stopped");
    drop(writer);
    drop(undo);
    Ok(DeviceLeft)
}

/// What the device says that the loop of the use, or the measurement, acts on.
pub(super) enum Said {
    Turned(bool),
    Visible(bool),
    /// The capture of the use is to start again (the measurement had its own).
    Again,
    // Of a measurement
    Pong(Exchange),
    Report(DeviceReport),
    Touched(DrawTouch),
    Info(String),
}

/// [Settle] of one use: what it did is logged when the use ends, however it ends. No picture from the painting
/// means that the screen was not made again, and the last picture stayed as it was.
struct Still(Settle);

impl Drop for Still {
    fn drop(&mut self) {
        super::log::line(&format!(
            "still screen: painted again {} times, {} pictures came of it",
            self.0.bursts, self.0.came
        ));
    }
}

/// What follows the pictures that are sent.
struct Sent {
    settle: Still,
    flush: Flush,
    delay: PictureDelay,
    /// When the last line of the pen's delay was due.
    logged: Instant,
}

impl Sent {
    fn another_capture(&mut self) {
        self.settle.0.reset();
        self.delay.restart(Instant::now());
    }

    /// The line of the log for the time since the last one, when the pen was used in it.
    fn say(&mut self, pen: PenDelay) {
        if let Some(line) = self.delay.line(pen, self.logged.elapsed()) {
            super::log::line(&line);
        }
        self.logged = Instant::now();
    }
}

/// Sends the pictures, with when the capture took each (none: it does not say). A write that fails is left: the loop
/// learns of the connection from the device's side, or from the writer being stalled.
async fn send_pictures(writer: &Writer, pictures: Vec<Vec<u8>>, stamps: &[u32], sent: &mut Sent) {
    let came = Instant::now();
    for (i, picture) in pictures.into_iter().enumerate() {
        let start = Instant::now();
        if writer.write_all(&protocol::video(&picture)).await.is_err() {
            break;
        }
        sent.delay
            .picture(came, stamps.get(i).copied(), start.elapsed());
        sent.settle.0.picture(Instant::now(), picture.len());
        sent.flush.picture(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(state: &str) -> Device {
        Device {
            serial: "HA2PPYVH".to_string(),
            state: state.to_string(),
            model: "TB323FU".to_string(),
        }
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn a_ready_device_is_used_at_once() {
        let ready = listed("device");
        assert_eq!(
            next_step(std::slice::from_ref(&ready), secs(0), false),
            Next::Use(ready)
        );
    }

    #[test]
    fn adb_is_started_again_once_when_it_lists_nothing() {
        assert_eq!(next_step(&[], secs(3), false), Next::Wait);
        assert_eq!(next_step(&[], secs(4), false), Next::Restart);
        // After the restart the new server gets time to see the device, and then it is over
        assert_eq!(next_step(&[], secs(5), true), Next::Wait);
        assert_eq!(next_step(&[], secs(14), true), Next::Wait);
        assert_eq!(next_step(&[], secs(15), true), Next::GiveUp);
    }

    #[test]
    fn a_device_that_is_not_ready_is_waited_for() {
        // `authorizing` is waited for as it is, `offline` gets one restart of the server
        assert_eq!(
            next_step(&[listed("authorizing")], secs(12), false),
            Next::Wait
        );
        assert_eq!(
            next_step(&[listed("authorizing")], secs(25), false),
            Next::GiveUp
        );
        assert_eq!(next_step(&[listed("offline")], secs(9), false), Next::Wait);
        assert_eq!(
            next_step(&[listed("offline")], secs(10), false),
            Next::Restart
        );
        assert_eq!(next_step(&[listed("offline")], secs(11), true), Next::Wait);
        assert_eq!(
            next_step(&[listed("offline")], secs(25), true),
            Next::GiveUp
        );
    }

    #[test]
    fn the_allowance_is_waited_for_longer_and_without_a_restart() {
        let waiting = [listed("unauthorized")];
        assert_eq!(next_step(&waiting, secs(30), false), Next::Wait);
        assert_eq!(next_step(&waiting, secs(40), false), Next::GiveUp);
    }
}
