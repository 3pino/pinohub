//! Taking the measurement (`measure`, Windows) inside a use, in place of its own capture, when the user asks for
//! it: the test screen on the virtual monitor (`canvas`), the captures of the settings that are compared, and what
//! the device says back.

use super::canvas::{Canvas, Command as Paint, Event};
use super::encoder::Encoder;
use super::inject::Input;
use super::measure::{
    self, DeviceReport, Exchange, Frame, Phase, Run, Setting, Tap, Variant, TOOL_TAP,
};
use super::protocol::{self, tune, Pictures};
use super::session::{blocking, Said, Writer};
use super::windows::{start_capture, Capture};
use super::{vdd, Diagnosed};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::AbortHandle;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::System::Threading::GetProcessTimes;

const MOVES: i32 = 20;
const TAPS: u32 = 20;
/// Questions for the time while the screen moves, this far apart.
const STREAM_QUESTIONS: u32 = 30;
const QUESTION_EVERY: Duration = Duration::from_millis(200);
const DRAW: Duration = Duration::from_secs(40);
/// What is sent to see how fast the line is, in pieces.
const BULK_PIECES: usize = 128;
const BULK_PIECE: usize = 256 * 1024;

pub(super) struct Context<'a> {
    pub ffmpeg: &'a Path,
    pub encoder: Encoder,
    pub fps: u32,
    /// The monitor's mode as the use has it (60 Hz, the way up the device is held).
    pub mode: vdd::Mode,
    pub writer: &'a Writer,
    pub input: &'a Input,
    pub sayings: &'a mut UnboundedReceiver<Said>,
    /// Whether the user's touches are given to the PC (the test's taps always are).
    pub open: &'a AtomicBool,
    pub epoch: Instant,
    /// When the device was last heard, in milliseconds after `epoch`.
    pub heard: &'a AtomicU64,
    /// The task that reads from the device.
    pub reading: AbortHandle,
    /// The user stopped it.
    pub cancel: &'a AtomicBool,
}

pub(super) struct Taken {
    pub outcome: Diagnosed,
    /// The device turned or hid its screen, which ended the measurement (or turned it before the start): the use
    /// is to act on it.
    pub saying: Option<Said>,
}

/// What is compared: the first is what the use does without a measurement.
fn settings(fps: u32, hz: u32) -> [Setting; 2] {
    const M: u8 = tune::MEASURING;
    let setting = |name, flags| Setting {
        name,
        capture_fps: fps,
        hz,
        flags,
    };
    [
        setting("now", M),
        setting("screen at its highest Hz", M | tune::MAX_REFRESH),
    ]
}

struct Measurement<'a> {
    cx: Context<'a>,
    run: Run,
    current: Option<Variant>,
    canvas: Option<Canvas>,
    capture: Option<Capture>,
    cutter: Pictures,
    chunk: Vec<u8>,
    seq: u32,
    phase: Phase,
    generation: u8,
    pongs: Vec<Exchange>,
    /// Before the first setting: a device that turns is followed, not taken as the end.
    settling: bool,
    /// The turn that was followed, for the use.
    turned: Option<Said>,
    interrupted: Option<Said>,
}

/// What came while waiting.
enum Came {
    Time,
    Tick,
    Picture(usize),
    Screen(Option<Event>),
    Device(Option<Said>),
}

fn save(run: &Run) {
    let Some(layout) = crate::data::layout() else {
        return;
    };
    let path = layout.display_measure_log();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(why) = std::fs::write(&path, run.report(&super::log::stamp())) {
        super::log::line(&format!("the measurement cannot be written: {why}"));
    }
}

/// The CPU time ffmpeg has used.
fn cpu_time(capture: Option<&Capture>) -> Option<Duration> {
    let handle = capture?.child.raw_handle()?;
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the handle is the child's, which lives; the times are valid for the call
    let got = unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) };
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // In 100 ns
    (got != 0).then(|| Duration::from_nanos((ticks(kernel) + ticks(user)) * 100))
}

impl Measurement<'_> {
    fn now(&self) -> u64 {
        self.cx.epoch.elapsed().as_micros() as u64
    }

    /// The device went away: nothing more can be measured.
    fn gone(&self) -> bool {
        let quiet = (self.cx.epoch.elapsed().as_millis() as u64)
            .saturating_sub(self.cx.heard.load(Ordering::Relaxed));
        self.cx.reading.is_finished()
            || self.cx.writer.stalled()
            || quiet > protocol::SILENCE.as_millis() as u64
    }

    fn over(&self) -> bool {
        self.cx.cancel.load(Ordering::Relaxed) || self.interrupted.is_some() || self.gone()
    }

    // `&mut`: the future is sent between threads, which a shared borrow of the whole would not be
    async fn write(&mut self, frame: &[u8]) -> bool {
        self.cx.writer.write_all(frame).await.is_ok()
    }

    /// Waits for `time`, sending on the pictures that come and noting what is said and seen.
    async fn pump(&mut self, time: Duration) {
        let until = tokio::time::Instant::now() + time;
        let mut tick = tokio::time::interval(Duration::from_millis(200));
        while !self.over() {
            let capture = self.capture.as_mut();
            let chunk = &mut self.chunk;
            let canvas = self.canvas.as_mut();
            let sayings = &mut *self.cx.sayings;
            let came = tokio::select! {
                _ = tokio::time::sleep_until(until) => Came::Time,
                _ = tick.tick() => Came::Tick,
                read = async {
                    match capture {
                        Some(capture) => capture.picture.read(chunk).await,
                        None => std::future::pending().await,
                    }
                } => Came::Picture(read.unwrap_or(0)),
                event = async {
                    match canvas {
                        Some(canvas) => canvas.events.recv().await,
                        None => std::future::pending().await,
                    }
                } => Came::Screen(event),
                saying = sayings.recv() => Came::Device(saying),
            };
            match came {
                Came::Time => return,
                Came::Tick => {}
                Came::Picture(0) => {
                    self.run.notes.push("the capture ended by itself".into());
                    self.capture = None;
                }
                Came::Picture(n) => {
                    let pictures = self.cutter.push(&self.chunk[..n]);
                    self.send(pictures).await;
                }
                Came::Screen(Some(event)) => self.saw(event),
                Came::Screen(None) => self.canvas = None,
                Came::Device(Some(saying)) => self.hear(saying),
                Came::Device(None) => return,
            }
        }
    }

    async fn send(&mut self, pictures: Vec<Vec<u8>>) {
        for picture in pictures {
            let out_us = self.now();
            if !self.write(&protocol::video(&picture)).await {
                return;
            }
            let written_us = self.now();
            let frame = Frame {
                seq: self.seq,
                phase: self.phase,
                bytes: picture.len(),
                key: measure::is_key(&picture),
                out_us,
                written_us,
            };
            self.seq += 1;
            if let Some(variant) = &mut self.current {
                variant.frames.push(frame);
            }
        }
    }

    fn saw(&mut self, event: Event) {
        let Some(variant) = &mut self.current else {
            return;
        };
        match event {
            Event::Touched { at, down: true } => variant.app_downs_us.push(at),
            Event::Painted { at } if self.phase != Phase::Draw => variant.painted_us.push(at),
            Event::Moved { at } => variant.cursor_moves.push(at),
            _ => {}
        }
    }

    fn hear(&mut self, saying: Said) {
        match saying {
            Said::Pong(exchange) => match &mut self.current {
                Some(variant) if self.phase == Phase::Stream => {
                    variant.stream_exchanges.push(exchange);
                }
                _ => self.pongs.push(exchange),
            },
            Said::Report(DeviceReport::Frames { generation, frames }) => {
                // Records come late: the setting they are of may be over
                let variant = self
                    .current
                    .iter_mut()
                    .chain(&mut self.run.variants)
                    .chain(&mut self.run.draw)
                    .find(|v| v.generation == generation);
                if let Some(variant) = variant {
                    variant
                        .device
                        .extend(frames.into_iter().map(|f| (f.seq, f)));
                }
            }
            Said::Report(DeviceReport::Bulk {
                bytes,
                first_ns,
                last_ns,
            }) => {
                let ms = last_ns.saturating_sub(first_ns) as f64 / 1e6;
                self.run.bulk = Some((bytes, ms));
            }
            Said::Touched(touch) if touch.times.tool == TOOL_TAP => {
                if touch.action == 0 {
                    if let Some(variant) = &mut self.current {
                        variant.taps.push(Tap {
                            sent_ns: touch.times.handled_ns,
                            recv_us: touch.recv_us,
                        });
                    }
                }
            }
            Said::Touched(touch) => {
                if self.phase == Phase::Draw {
                    self.run.touches.push(touch);
                }
            }
            Said::Info(line) => {
                let line = format!("device: {line}");
                if !self.run.header.contains(&line) {
                    self.run.header.push(line);
                }
            }
            Said::Turned(landscape) => {
                let shaped = vdd::shaped(self.cx.mode, landscape);
                if self.settling {
                    self.cx.mode = shaped;
                    self.turned = Some(saying);
                } else if shaped != self.cx.mode {
                    self.stopped_by(saying);
                }
            }
            Said::Visible(false) => self.stopped_by(saying),
            // `Again` is of a measurement before, whose capture the use had not started again yet: this one has its own
            Said::Visible(true) | Said::Again => {}
        }
    }

    fn stopped_by(&mut self, saying: Said) {
        self.run
            .notes
            .push("the device turned or left the screen: the measurement stops".into());
        self.interrupted = Some(saying);
    }

    /// Questions for the time with nothing else going: the clocks, and the line when it is free.
    async fn calibrate(&mut self) {
        self.phase = Phase::Settle;
        self.pongs.clear();
        for _ in 0..30 {
            let sent = self.now();
            self.write(&protocol::sync(sent)).await;
            self.pump(Duration::from_millis(25)).await;
        }
        self.pump(Duration::from_millis(300)).await;
        if let Some(calibration) = measure::calibrate(&self.pongs) {
            self.run.clock.calibrations.push(calibration);
        }
    }

    async fn line_speed(&mut self) {
        for piece in 0..BULK_PIECES {
            if !self
                .write(&protocol::bulk(BULK_PIECE, piece + 1 == BULK_PIECES))
                .await
            {
                return;
            }
        }
        for _ in 0..30 {
            if self.run.bulk.is_some() || self.over() {
                break;
            }
            self.pump(Duration::from_millis(100)).await;
        }
    }

    /// The test screen over the monitor.
    fn show(&mut self, monitor: &vdd::Monitor, title: &str, line: &str) -> Result<(), String> {
        self.canvas = None;
        let rect = (monitor.left, monitor.top, monitor.width, monitor.height);
        let canvas = Canvas::open(rect, self.cx.epoch)?;
        canvas.send(Paint::Text(title.into(), line.into()));
        self.canvas = Some(canvas);
        Ok(())
    }

    fn paint(&self, command: Paint) {
        if let Some(canvas) = &self.canvas {
            canvas.send(command);
        }
    }

    /// The monitor and the device as `setting` says, the test screen, and the capture.
    async fn start(
        &mut self,
        setting: Setting,
        title: &str,
        line: &str,
    ) -> Result<vdd::Monitor, String> {
        self.phase = Phase::Settle;
        let mode = vdd::Mode {
            hz: setting.hz,
            ..self.cx.mode
        };
        self.canvas = None;
        let monitor = blocking(move || vdd::turn(mode)).await??;
        self.generation += 1;
        self.current = Some(Variant::new(setting, self.generation));
        self.write(&protocol::measure_tune(setting.flags, self.generation))
            .await;
        self.write(&protocol::config(
            mode.width as u16,
            mode.height as u16,
            self.cx.fps as u8,
            self.cx.input.takes_pen(),
        ))
        .await;
        self.seq = 0;
        self.cutter = Pictures::new();
        // The window before the capture, whose first picture needs something that changed on the monitor
        self.show(&monitor, title, line)?;
        let mut capture = start_capture(
            self.cx.ffmpeg,
            self.cx.encoder,
            mode,
            self.cx.fps,
            setting.capture_fps,
            monitor.output_index,
        )
        .await?;
        // And again: Windows may make the monitor again after its mode changed, which is over once the capture runs,
        // and a window that was on it then is left on another screen
        let monitor = blocking(vdd::find_monitor).await?.unwrap_or(monitor);
        self.cx.input.follow(&monitor);
        self.show(&monitor, title, line)?;
        let first = std::mem::take(&mut capture.first);
        self.capture = Some(capture);
        let pictures = self.cutter.push(&first);
        self.send(pictures).await;
        Ok(monitor)
    }

    /// Ends the capture and takes what the device still has of its pictures.
    async fn stop(&mut self) {
        self.phase = Phase::Settle;
        if let Some(mut capture) = self.capture.take() {
            let _ = capture.child.kill().await;
        }
        self.pump(Duration::from_millis(300)).await;
        let sent = self.now();
        self.write(&protocol::sync(sent)).await;
        self.pump(Duration::from_millis(400)).await;
    }

    /// One setting: the pointer moved, the taps, and the screen that moves.
    async fn try_setting(&mut self, setting: Setting) -> Result<(), String> {
        let monitor = self
            .start(
                setting,
                "診断中",
                "画面に触れず、約 1 分お待ちください",
            )
            .await?;
        self.pump(Duration::from_millis(1500)).await;

        self.phase = Phase::Cursor;
        for i in 0..MOVES {
            if self.over() {
                return Ok(());
            }
            let x = monitor.left + monitor.width / 4 + (i % 5) * monitor.width / 10;
            let y = monitor.top + monitor.height / 2 + (i / 5) * 40;
            self.paint(Paint::Pointer(Some((x, y))));
            self.pump(Duration::from_millis(150)).await;
        }
        self.paint(Paint::Pointer(None));
        self.phase = Phase::Settle;
        self.pump(Duration::from_millis(400)).await;

        self.phase = Phase::Tap;
        for _ in 0..TAPS {
            if self.over() {
                return Ok(());
            }
            self.write(&protocol::measure_tap(32768, 32768)).await;
            self.pump(Duration::from_millis(250)).await;
        }
        self.phase = Phase::Settle;
        self.pump(Duration::from_millis(300)).await;

        self.phase = Phase::Stream;
        self.paint(Paint::Animate(true));
        let (cpu, since) = (cpu_time(self.capture.as_ref()), Instant::now());
        for _ in 0..STREAM_QUESTIONS {
            if self.over() {
                return Ok(());
            }
            let sent = self.now();
            self.write(&protocol::sync(sent)).await;
            self.pump(QUESTION_EVERY).await;
        }
        let used = cpu_time(self.capture.as_ref())
            .zip(cpu)
            .map(|(now, then)| (now - then).as_secs_f64() / since.elapsed().as_secs_f64() * 100.0);
        if let Some(variant) = &mut self.current {
            variant.cpu = used;
        }
        self.paint(Paint::Animate(false));
        Ok(())
    }

    /// The user draws: the touches of a person, taken both ways (at once, and with the screen's refresh) in turn.
    async fn draw(&mut self, setting: Setting) -> Result<(), String> {
        let setting = Setting {
            name: "draw",
            flags: setting.flags | tune::ALTERNATE_UNBUFFERED,
            ..setting
        };
        self.start(
            setting,
            "指やペンで線を描いてください",
            "約 40 秒で終わります",
        )
        .await?;
        self.paint(Paint::Draw(true));
        self.phase = Phase::Draw;
        self.cx.open.store(true, Ordering::Relaxed);
        self.pump(DRAW).await;
        self.cx.open.store(false, Ordering::Relaxed);
        self.cx.input.release();
        Ok(())
    }

    async fn all(&mut self) {
        // The device's screen may still be turning into the way it is used
        self.settling = true;
        self.pump(Duration::from_millis(1500)).await;
        self.settling = false;
        self.calibrate().await;
        self.run.idle_rtt_us = self.pongs.iter().map(Exchange::rtt_us).collect();
        self.line_speed().await;
        let settings = settings(self.cx.fps, self.cx.mode.hz);
        for setting in settings {
            if self.over() {
                return;
            }
            super::log::line(&format!("measuring: {}", setting.name));
            if let Err(why) = self.try_setting(setting).await {
                self.run.notes.push(format!("[{}] {why}", setting.name));
            }
            self.stop().await;
            self.run.variants.extend(self.current.take());
            save(&self.run);
        }
        if self.over() || self.run.variants.is_empty() {
            return;
        }
        self.calibrate().await;
        if let Err(why) = self.draw(settings[0]).await {
            self.run.notes.push(format!("[draw] {why}"));
        }
        // Everything is written before the end is told: a report made at once has it
        self.phase = Phase::Settle;
        self.paint(Paint::Draw(false));
        self.pump(Duration::from_millis(700)).await;
        // The device sends what it has of the pictures when it is asked for the time
        self.calibrate().await;
        self.run.draw = self.current.take();
        save(&self.run);
        if !self.over() && self.run.measured() {
            // Told while the capture still shows it on the device
            self.paint(Paint::Text("診断が完了しました".into(), String::new()));
            self.pump(Duration::from_secs(4)).await;
        }
        self.stop().await;
    }

    /// The use as it was: the monitor in its mode, and the device doing as it does.
    async fn restore(&mut self, mode: vdd::Mode) {
        if let Some(mut capture) = self.capture.take() {
            let _ = capture.child.kill().await;
        }
        self.run.variants.extend(self.current.take());
        self.canvas = None;
        self.write(&protocol::measure_tune(0, 0)).await;
        match blocking(move || vdd::turn(mode)).await {
            Ok(Ok(monitor)) => self.cx.input.follow(&monitor),
            Ok(Err(why)) | Err(why) => self.run.notes.push(format!("the monitor: {why}")),
        }
    }
}

/// Takes the measurement and leaves the use as it was.
pub(super) async fn run(cx: Context<'_>) -> Taken {
    cx.open.store(false, Ordering::Relaxed);
    let header = vec![format!(
        "pc: Pinohub {}, {:?}, monitor {}x{} at {} Hz, {} fps",
        env!("CARGO_PKG_VERSION"),
        cx.encoder,
        cx.mode.width,
        cx.mode.height,
        cx.mode.hz,
        cx.fps
    )];
    let mode = cx.mode;
    let mut measurement = Measurement {
        cx,
        run: Run {
            header,
            ..Run::default()
        },
        current: None,
        canvas: None,
        capture: None,
        cutter: Pictures::new(),
        chunk: vec![0u8; 1 << 16],
        seq: 0,
        phase: Phase::Settle,
        generation: 0,
        pongs: Vec::new(),
        settling: false,
        turned: None,
        interrupted: None,
    };
    super::log::line("the measurement starts");
    measurement.all().await;
    let outcome = if measurement.cx.cancel.load(Ordering::Relaxed) {
        measurement.run.notes.push("stopped by the user".into());
        Diagnosed::Cancelled
    } else if measurement.interrupted.is_some() {
        Diagnosed::Failed("デバイスの画面が切り替わりました")
    } else if measurement.gone() {
        Diagnosed::Failed("デバイスとの接続が切れました")
    } else if !measurement.run.measured() {
        Diagnosed::Failed("診断できませんでした")
    } else {
        Diagnosed::Done
    };
    // The mode the use has: a turn that was followed is told to the use, which turns the monitor again
    measurement.restore(mode).await;
    measurement.cx.open.store(true, Ordering::Relaxed);
    save(&measurement.run);
    for line in measurement.run.short() {
        super::log::line(&line);
    }
    super::log::line(&match outcome {
        Diagnosed::Failed(why) => format!("the measurement has no result: {why}"),
        Diagnosed::Cancelled => "the measurement was stopped".to_string(),
        _ => "the measurement is complete".to_string(),
    });
    Taken {
        outcome,
        saying: measurement.interrupted.or(measurement.turned),
    }
}
