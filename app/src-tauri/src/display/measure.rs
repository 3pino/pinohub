//! The measurement of the extra screen's delay, which a beta takes by itself (development/display.md): what the
//! device says back, its clock against this PC's, the statistics and the report. `measure_run` (Windows) takes it.
//!
//! Times of this PC are microseconds after the start of the use (`*_us`); times of the device are its own
//! monotonic clock in nanoseconds (`*_ns`). A time that includes only the device's clock needs no correction.

use std::collections::HashMap;
use std::fmt::Write;

/// What is measured once on a PC. A change of what is measured gets the next number.
pub const ROUND: u32 = 1;
/// A measurement that did not finish is taken again at the next use, this many times in all.
pub const ATTEMPTS: u32 = 3;
/// A picture of at least this many bytes is one of the patch that the test screen paints, not one of the pointer.
pub const PATCH_BYTES: usize = 2048;

fn round_line() -> String {
    format!("round {ROUND} attempt ")
}

fn done_line() -> String {
    format!("done round {ROUND}")
}

/// The number of the attempt to make now, or none: only a beta (`X.Y.Z-beta.N`) measures, once, and `earlier` (the
/// report of before, empty when there is none) says what was done.
pub fn attempt_now(version: &str, earlier: &str) -> Option<u32> {
    if !version.contains('-') || earlier.lines().any(|l| l == done_line()) {
        return None;
    }
    let made = earlier
        .lines()
        .find_map(|l| l.strip_prefix(&round_line()))
        .and_then(|rest| rest.split_whitespace().next()?.parse::<u32>().ok())
        .unwrap_or(0);
    (made < ATTEMPTS).then_some(made + 1)
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// One question for the time and its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exchange {
    pub sent_us: u64,
    pub got_ns: u64,
    pub answered_ns: u64,
    pub back_us: u64,
}

/// `PONG`: the time of `SYNC` given back, when the device got it and when it answered.
pub fn parse_pong(payload: &[u8], back_us: u64) -> Option<Exchange> {
    Some(Exchange {
        sent_us: u64_at(payload, 0)?,
        got_ns: u64_at(payload, 8)?,
        answered_ns: u64_at(payload, 16)?,
        back_us,
    })
}

impl Exchange {
    /// The time on the line, both ways.
    pub fn rtt_us(&self) -> f64 {
        (self.back_us as f64 - self.sent_us as f64)
            - (self.answered_ns as f64 - self.got_ns as f64) / 1000.0
    }

    /// The device's clock less this PC's, when both ways took as long.
    fn offset_us(&self) -> f64 {
        ((self.got_ns as f64 / 1000.0 - self.sent_us as f64)
            + (self.answered_ns as f64 / 1000.0 - self.back_us as f64))
            / 2.0
    }
}

/// What a run of exchanges says about the two clocks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Calibration {
    pub at_us: u64,
    pub offset_us: f64,
    /// Half of the shortest round trip: how far off the offset can be.
    pub error_us: f64,
}

/// The exchange with the shortest round trip has the least room for one way to have taken longer than the other.
pub fn calibrate(exchanges: &[Exchange]) -> Option<Calibration> {
    let best = exchanges
        .iter()
        .min_by(|a, b| a.rtt_us().total_cmp(&b.rtt_us()))?;
    Some(Calibration {
        at_us: best.back_us,
        offset_us: best.offset_us(),
        error_us: (best.rtt_us() / 2.0).max(0.0),
    })
}

/// The clocks of the two ends, from a calibration at the start and one at the end (they drift).
#[derive(Debug, Clone, Default)]
pub struct Clock {
    pub calibrations: Vec<Calibration>,
}

impl Clock {
    fn offset_at(&self, pc_us: f64) -> f64 {
        match (self.calibrations.first(), self.calibrations.last()) {
            (Some(a), Some(b)) if b.at_us > a.at_us => {
                let along = (pc_us - a.at_us as f64) / (b.at_us - a.at_us) as f64;
                a.offset_us + (b.offset_us - a.offset_us) * along
            }
            (Some(a), _) => a.offset_us,
            _ => 0.0,
        }
    }

    /// A time of the device as a time of this PC (microseconds).
    pub fn pc_us(&self, device_ns: u64) -> f64 {
        let device_us = device_ns as f64 / 1000.0;
        let offset = self.offset_at(device_us - self.offset_at(0.0));
        device_us - offset
    }
}

/// What the device says of one picture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeviceFrame {
    /// Its number among the pictures after the last `CONFIG`.
    pub seq: u32,
    /// The whole of it had come.
    pub recv_ns: u64,
    /// The decoder had taken it.
    pub queued_ns: u64,
    /// The decoder gave it back.
    pub output_ns: u64,
    /// The screen showed it (0: not said).
    pub rendered_ns: u64,
    /// The pictures that were in the decoder when it gave this one back.
    pub held: u8,
}

const DEVICE_FRAME_BYTES: usize = 4 + 8 * 4 + 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceReport {
    Frames {
        generation: u8,
        frames: Vec<DeviceFrame>,
    },
    /// The bytes of `BULK` that came, and when the first and the last of them did.
    Bulk {
        bytes: u64,
        first_ns: u64,
        last_ns: u64,
    },
}

/// `REPORT`: `[1, generation, count: u16, records]` or `[2, bytes, first, last]`.
pub fn parse_report(payload: &[u8]) -> Option<DeviceReport> {
    match *payload.first()? {
        1 => {
            let generation = *payload.get(1)?;
            let count = usize::from(u16::from_be_bytes(payload.get(2..4)?.try_into().ok()?));
            let frames = payload
                .get(4..4 + count * DEVICE_FRAME_BYTES)?
                .as_chunks::<DEVICE_FRAME_BYTES>()
                .0
                .iter()
                .map(|r| {
                    Some(DeviceFrame {
                        seq: u32::from_be_bytes(r.get(0..4)?.try_into().ok()?),
                        recv_ns: u64_at(r, 4)?,
                        queued_ns: u64_at(r, 12)?,
                        output_ns: u64_at(r, 20)?,
                        rendered_ns: u64_at(r, 28)?,
                        held: *r.get(36)?,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some(DeviceReport::Frames { generation, frames })
        }
        2 => Some(DeviceReport::Bulk {
            bytes: u64_at(payload, 1)?,
            first_ns: u64_at(payload, 9)?,
            last_ns: u64_at(payload, 17)?,
        }),
        _ => None,
    }
}

/// What the device puts after the position of a `TOUCH` while it is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchTimes {
    /// When the screen read the touch (Android's time of the event).
    pub event_ns: u64,
    /// When Pinohub got it, which is when it sends it.
    pub handled_ns: u64,
    /// Android's tool type (1 finger, 2 stylus, 4 eraser); 255: the measurement's own tap.
    pub tool: u8,
    /// 0..=65535 for 0..=1.
    pub pressure: u16,
    /// Radians from upright, times 10000.
    pub tilt: u16,
    /// The touch was asked for without waiting for the screen's refresh.
    pub unbuffered: bool,
}

pub const TOOL_TAP: u8 = 255;

/// The times after the 6 bytes of a touch; none from a device that is not measured.
pub fn parse_touch_times(payload: &[u8]) -> Option<TouchTimes> {
    Some(TouchTimes {
        event_ns: u64_at(payload, 6)?,
        handled_ns: u64_at(payload, 14)?,
        tool: *payload.get(22)?,
        pressure: u16::from_be_bytes(payload.get(23..25)?.try_into().ok()?),
        tilt: u16::from_be_bytes(payload.get(25..27)?.try_into().ok()?),
        unbuffered: *payload.get(27)? & 1 != 0,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub n: usize,
    pub median: f64,
    pub p90: f64,
    pub max: f64,
}

pub fn stats(values: &[f64]) -> Option<Stats> {
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    sorted.sort_by(f64::total_cmp);
    let at = |share: f64| sorted[((sorted.len() - 1) as f64 * share).round() as usize];
    (!sorted.is_empty()).then(|| Stats {
        n: sorted.len(),
        median: at(0.5),
        p90: at(0.9),
        max: at(1.0),
    })
}

/// `median / p90 / max (n)`, or `-`.
pub fn show(values: &[f64]) -> String {
    match stats(values) {
        Some(s) => format!("{:.1} / {:.1} / {:.1} (n={})", s.median, s.p90, s.max, s.n),
        None => "-".to_string(),
    }
}

fn median(values: &[f64]) -> Option<f64> {
    stats(values).map(|s| s.median)
}

/// What a picture was taken for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The start of a setting, and what is between the parts.
    Settle,
    /// The pointer moved over the monitor: the picture needs no painting by Windows.
    Cursor,
    /// A tap of the device, painted by the test screen.
    Tap,
    /// The test screen moves all the time.
    Stream,
    /// The user draws.
    Draw,
}

/// A picture that went to the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub seq: u32,
    pub phase: Phase,
    pub bytes: usize,
    pub key: bool,
    /// When ffmpeg took it from the screen, in milliseconds after its first one.
    pub time_ms: u32,
    /// All of it had come from ffmpeg.
    pub out_us: u64,
    /// All of it was given to the connection.
    pub written_us: u64,
}

/// A tap that the device made for the measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tap {
    pub sent_ns: u64,
    pub recv_us: u64,
}

/// A time of the test screen that is this far after what it came of belongs to it.
const SOON_US: u64 = 150_000;

/// The first of `times` (in order) from `after` on, when it is soon after.
fn soon(times: &[u64], after: u64) -> Option<u64> {
    times
        .iter()
        .copied()
        .find(|&t| t >= after)
        .filter(|t| t - after < SOON_US)
}

/// Whether a picture can be decoded on its own (it holds an IDR slice).
pub fn is_key(access_unit: &[u8]) -> bool {
    access_unit
        .windows(4)
        .find(|w| w[..3] == [0, 0, 1] && matches!(w[3] & 0x1f, 1 | 5))
        .is_some_and(|w| w[3] & 0x1f == 5)
}

/// A way of capturing and showing that is tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setting {
    pub name: &'static str,
    pub capture_fps: u32,
    pub hz: u32,
    /// The flags of `MEASURE` (`protocol::tune`).
    pub flags: u8,
}

/// What came of one setting.
#[derive(Debug, Clone)]
pub struct Variant {
    pub setting: Setting,
    pub generation: u8,
    pub frames: Vec<Frame>,
    pub device: HashMap<u32, DeviceFrame>,
    pub taps: Vec<Tap>,
    /// When the test screen got a touch that went down, and when it had painted for one.
    pub app_downs_us: Vec<u64>,
    pub painted_us: Vec<u64>,
    pub cursor_moves: Vec<u64>,
    /// Questions for the time while the pictures stream: the small messages' way under load.
    pub stream_exchanges: Vec<Exchange>,
    /// ffmpeg's CPU, in percent of one core.
    pub cpu: Option<f64>,
}

/// The parts of one tap's way, in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TapTimes {
    /// Sent by the device to shown on it (the device's clock only).
    pub total: Option<f64>,
    /// Device to PC.
    pub up: Option<f64>,
    /// PC got it to the test screen got it.
    pub inject: Option<f64>,
    /// Painted to the picture out of ffmpeg.
    pub capture: Option<f64>,
    /// Out of ffmpeg to in the device.
    pub send: Option<f64>,
    pub decode: Option<f64>,
    pub show: Option<f64>,
    /// Sent by the device to decoded on it: what stands for the total on a device that does not tell of showing.
    pub decoded: Option<f64>,
}

fn since_ms(later_ns: u64, earlier_ns: u64) -> Option<f64> {
    (later_ns > 0 && earlier_ns > 0).then_some((later_ns as f64 - earlier_ns as f64) / 1e6)
}

impl Variant {
    pub fn new(setting: Setting, generation: u8) -> Self {
        Self {
            setting,
            generation,
            frames: Vec::new(),
            device: HashMap::new(),
            taps: Vec::new(),
            app_downs_us: Vec::new(),
            painted_us: Vec::new(),
            cursor_moves: Vec::new(),
            stream_exchanges: Vec::new(),
            cpu: None,
        }
    }

    /// The device decoded at least half of the pictures.
    pub fn shows(&self) -> bool {
        let decoded = self.device.values().filter(|d| d.output_ns > 0).count();
        !self.frames.is_empty() && decoded * 2 >= self.frames.len()
    }

    pub fn tap_times(&self, clock: &Clock) -> Vec<TapTimes> {
        self.taps
            .iter()
            .map(|tap| {
                let app = soon(&self.app_downs_us, tap.recv_us);
                let mut times = TapTimes {
                    up: Some((tap.recv_us as f64 - clock.pc_us(tap.sent_ns)) / 1000.0),
                    inject: app.map(|app| (app as f64 - tap.recv_us as f64) / 1000.0),
                    ..TapTimes::default()
                };
                let Some(painted) = app.and_then(|app| soon(&self.painted_us, app)) else {
                    return times;
                };
                let Some(frame) = self.frames.iter().find(|f| {
                    f.phase == Phase::Tap && f.out_us >= painted && f.bytes >= PATCH_BYTES
                }) else {
                    return times;
                };
                times.capture = Some((frame.out_us - painted) as f64 / 1000.0);
                if let Some(d) = self.device.get(&frame.seq) {
                    times.send = Some((clock.pc_us(d.recv_ns) - frame.out_us as f64) / 1000.0);
                    times.decode = since_ms(d.output_ns, d.recv_ns);
                    times.show = since_ms(d.rendered_ns, d.output_ns);
                    times.total = since_ms(d.rendered_ns, tap.sent_ns);
                    times.decoded = since_ms(d.output_ns, tap.sent_ns);
                }
                times
            })
            .collect()
    }

    /// The pointer moved to the picture out of ffmpeg: the capture and the encoding alone.
    pub fn cursor_times(&self) -> Vec<f64> {
        self.cursor_moves
            .iter()
            .filter_map(|&moved| {
                self.frames
                    .iter()
                    .find(|f| f.phase == Phase::Cursor && f.out_us >= moved)
                    .map(|f| (f.out_us - moved) as f64 / 1000.0)
            })
            // A move that made no picture took the next move's
            .filter(|ms| *ms < 120.0)
            .collect()
    }

    /// The pictures of `phase` in one line each: the way to the device and on it, and what piles up.
    pub fn stream_lines(&self, phase: Phase, clock: &Clock) -> String {
        let frames: Vec<&Frame> = self.frames.iter().filter(|f| f.phase == phase).collect();
        let mut out = String::new();
        let (Some(first), Some(last)) = (frames.first(), frames.last()) else {
            return "    no picture\n".to_string();
        };
        let seconds = (last.out_us.saturating_sub(first.out_us) as f64 / 1e6).max(0.001);
        let bytes: usize = frames.iter().map(|f| f.bytes).sum();
        let shown: Vec<(&Frame, &DeviceFrame)> = frames
            .iter()
            .filter_map(|f| Some((*f, self.device.get(&f.seq)?)))
            .collect();
        let _ = writeln!(
            out,
            "    pictures {} in {seconds:.1} s: {:.1} a second, {:.1} Mbit/s, {:.0} KB each; the device told {} of them",
            frames.len(),
            (frames.len() - 1) as f64 / seconds,
            bytes as f64 * 8.0 / 1e6 / seconds,
            bytes as f64 / 1024.0 / frames.len() as f64,
            shown.len()
        );
        let send = |key: Option<bool>| -> Vec<f64> {
            shown
                .iter()
                .filter(|(f, _)| key.is_none_or(|k| f.key == k))
                .map(|(f, d)| (clock.pc_us(d.recv_ns) - f.out_us as f64) / 1000.0)
                .collect()
        };
        let _ = writeln!(out, "    send PC->device (USB) {}", show(&send(None)));
        let _ = writeln!(out, "      of key frames       {}", show(&send(Some(true))));
        let decode: Vec<f64> = shown
            .iter()
            .filter_map(|(_, d)| since_ms(d.output_ns, d.recv_ns))
            .collect();
        let _ = writeln!(out, "    decode                {}", show(&decode));
        let on_screen: Vec<f64> = shown
            .iter()
            .filter_map(|(_, d)| since_ms(d.rendered_ns, d.output_ns))
            .collect();
        let _ = writeln!(out, "    show                  {}", show(&on_screen));
        let _ = writeln!(
            out,
            "    pictures in the decoder, at most {}",
            shown.iter().map(|(_, d)| d.held).max().unwrap_or(0)
        );
        // The pictures that had left the PC and were not yet on the device's screen when the next one left
        let done = |d: &DeviceFrame| clock.pc_us(d.rendered_ns.max(d.output_ns));
        let waiting: Vec<f64> = shown
            .iter()
            .map(|(f, _)| {
                shown
                    .iter()
                    .filter(|(g, d)| g.seq < f.seq && done(d) > f.written_us as f64)
                    .count() as f64
            })
            .collect();
        let _ = writeln!(out, "    sent and not shown yet {}", show(&waiting));
        // ffmpeg tells when it took a picture: a picture that comes out later than the others waited in ffmpeg
        let lag: Vec<f64> = frames
            .iter()
            .map(|f| f.out_us as f64 / 1000.0 - f64::from(f.time_ms))
            .collect();
        let least = lag.iter().copied().fold(f64::INFINITY, f64::min);
        let late: Vec<f64> = lag.iter().map(|l| l - least).collect();
        let _ = writeln!(out, "    waited in ffmpeg      {}", show(&late));
        let apart: Vec<f64> = frames
            .windows(2)
            .map(|w| f64::from(w[1].time_ms.saturating_sub(w[0].time_ms)))
            .collect();
        let _ = writeln!(out, "    taken every           {}", show(&apart));
        out
    }

    /// The setting's part of the report.
    pub fn summary(&self, clock: &Clock) -> String {
        let s = self.setting;
        let mut out = format!(
            "[{}] capture {} a second, monitor {} Hz, flags {}; ffmpeg CPU {}\n",
            s.name,
            s.capture_fps,
            s.hz,
            s.flags,
            self.cpu
                .map_or_else(|| "-".to_string(), |c| format!("{c:.0}%"))
        );
        let taps = self.tap_times(clock);
        let part =
            |f: fn(&TapTimes) -> Option<f64>| -> Vec<f64> { taps.iter().filter_map(f).collect() };
        let rows: [(&str, Vec<f64>); 8] = [
            ("total: tap to shown  ", part(|t| t.total)),
            ("  up device->PC (USB)", part(|t| t.up)),
            ("  into Windows       ", part(|t| t.inject)),
            ("  painted->encoded   ", part(|t| t.capture)),
            ("  send PC->dev (USB) ", part(|t| t.send)),
            ("  decode             ", part(|t| t.decode)),
            ("  show               ", part(|t| t.show)),
            ("tap to decoded       ", part(|t| t.decoded)),
        ];
        let _ = writeln!(out, "  {} taps", self.taps.len());
        for (name, values) in &rows {
            let _ = writeln!(out, "  {name} {}", show(values));
        }
        let cursor = self.cursor_times();
        if !cursor.is_empty() {
            let _ = writeln!(
                out,
                "  pointer moved->encoded (no painting) {}",
                show(&cursor)
            );
        }
        out.push_str("  while the screen moves:\n");
        out.push_str(&self.stream_lines(Phase::Stream, clock));
        let x = &self.stream_exchanges;
        let rtt: Vec<f64> = x.iter().map(|x| x.rtt_us() / 1000.0).collect();
        let down: Vec<f64> = x
            .iter()
            .map(|x| (clock.pc_us(x.got_ns) - x.sent_us as f64) / 1000.0)
            .collect();
        let up: Vec<f64> = x
            .iter()
            .map(|x| (x.back_us as f64 - clock.pc_us(x.answered_ns)) / 1000.0)
            .collect();
        let _ = writeln!(out, "    small message, there and back {}", show(&rtt));
        let _ = writeln!(out, "      PC->device (USB)    {}", show(&down));
        let _ = writeln!(out, "      device->PC (USB)    {}", show(&up));
        out
    }

    /// A few rows of what the numbers come from.
    fn raw(&self, out: &mut String) {
        for t in &self.taps {
            let _ = writeln!(out, "tap,{},{},{}", self.setting.name, t.sent_ns, t.recv_us);
        }
        for f in self
            .frames
            .iter()
            .filter(|f| f.phase != Phase::Settle)
            .step_by(4)
        {
            let d = self.device.get(&f.seq).copied().unwrap_or_default();
            let _ = writeln!(
                out,
                "frame,{},{:?},{},{},{},{},{},{},{},{},{},{}",
                self.setting.name,
                f.phase,
                f.seq,
                f.bytes,
                u8::from(f.key),
                f.out_us,
                f.written_us,
                d.recv_ns,
                d.queued_ns,
                d.output_ns,
                d.rendered_ns,
                d.held
            );
        }
    }
}

/// A touch of the user while drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawTouch {
    pub times: TouchTimes,
    pub recv_us: u64,
    /// 0 down, 1 move, 2 up, 3 cancel.
    pub action: u8,
}

/// The whole of one measurement.
#[derive(Debug, Default)]
pub struct Run {
    pub attempt: u32,
    /// Facts about the PC and the device, one a line.
    pub header: Vec<String>,
    pub clock: Clock,
    /// Round trips before any picture streams.
    pub idle_rtt_us: Vec<f64>,
    /// Bytes to the device, and the milliseconds they took.
    pub bulk: Option<(u64, f64)>,
    pub variants: Vec<Variant>,
    pub draw: Option<Variant>,
    pub touches: Vec<DrawTouch>,
    pub notes: Vec<String>,
    pub done: bool,
}

impl Run {
    /// A tap of the use as it is was followed to the device's decoder: what the measurement is for.
    pub fn measured(&self) -> bool {
        self.variants.iter().any(|v| {
            v.setting.name == "now" && v.tap_times(&self.clock).iter().any(|t| t.decode.is_some())
        })
    }

    fn draw_summary(&self) -> String {
        let Some(draw) = &self.draw else {
            return String::new();
        };
        let mut out = String::from("[draw] the user's touches\n");
        for unbuffered in [false, true] {
            let waited: Vec<f64> = self
                .touches
                .iter()
                .filter(|t| t.times.unbuffered == unbuffered && t.action == 1)
                .filter_map(|t| since_ms(t.times.handled_ns, t.times.event_ns))
                .collect();
            let name = if unbuffered {
                "taken at once"
            } else {
                "with the screen's refresh"
            };
            let _ = writeln!(out, "  in Android, {name}: {}", show(&waited));
        }
        let up: Vec<f64> = self
            .touches
            .iter()
            .map(|t| (t.recv_us as f64 - self.clock.pc_us(t.times.handled_ns)) / 1000.0)
            .collect();
        let _ = writeln!(out, "  up device->PC (USB) {}", show(&up));
        let inject: Vec<f64> = self
            .touches
            .iter()
            .filter(|t| t.action == 0)
            .filter_map(|t| {
                let app = soon(&draw.app_downs_us, t.recv_us)?;
                Some((app - t.recv_us) as f64 / 1000.0)
            })
            .collect();
        let _ = writeln!(out, "  into Windows        {}", show(&inject));
        let mut tools: Vec<u8> = self.touches.iter().map(|t| t.times.tool).collect();
        tools.sort_unstable();
        tools.dedup();
        let pressure: Vec<u16> = self.touches.iter().map(|t| t.times.pressure).collect();
        let _ = writeln!(
            out,
            "  tools {tools:?} (1 finger, 2 stylus, 4 eraser); pressure {}..{} of 65535; tilt up to {:.2} rad",
            pressure.iter().min().copied().unwrap_or(0),
            pressure.iter().max().copied().unwrap_or(0),
            f64::from(self.touches.iter().map(|t| t.times.tilt).max().unwrap_or(0)) / 10000.0
        );
        out.push_str(&draw.stream_lines(Phase::Draw, &self.clock));
        out
    }

    /// The numbers that answer whether the cable is the slow part.
    fn link_summary(&self) -> String {
        let mut out = String::from("[link]\n");
        let c = &self.clock.calibrations;
        if let Some(first) = c.first() {
            let drift = c.last().map_or(0.0, |l| l.offset_us - first.offset_us);
            let _ = writeln!(
                out,
                "  clock of the device: known to +-{:.2} ms; drift during the measurement {:.2} ms",
                first.error_us / 1000.0,
                drift / 1000.0
            );
        }
        let idle: Vec<f64> = self.idle_rtt_us.iter().map(|r| r / 1000.0).collect();
        let _ = writeln!(
            out,
            "  round trip, nothing else on the line: {}",
            show(&idle)
        );
        let rate = self
            .bulk
            .map(|(bytes, ms)| bytes as f64 / 1e6 / (ms / 1000.0).max(0.001));
        if let Some(rate) = rate {
            let _ = writeln!(out, "  the line takes {rate:.1} MB/s to the device");
        }
        if let Some(base) = self.variants.first() {
            let taps = base.tap_times(&self.clock);
            let up = median(&taps.iter().filter_map(|t| t.up).collect::<Vec<_>>());
            let send = median(&taps.iter().filter_map(|t| t.send).collect::<Vec<_>>());
            let total = median(&taps.iter().filter_map(|t| t.total).collect::<Vec<_>>());
            if let (Some(up), Some(send), Some(total)) = (up, send, total) {
                let _ = writeln!(
                    out,
                    "  USB in the way of a tap now: up {up:.1} + send {send:.1} = {:.1} ms of {total:.1} ms",
                    up + send
                );
            }
        }
        out
    }

    /// The report: rows of the numbers first, the summary last (the diagnostic report takes the end of a file).
    pub fn report(&self, when: &str) -> String {
        let mut out = format!(
            "{}{} of the measurement, {when}\n",
            round_line(),
            self.attempt
        );
        for v in self.variants.iter().chain(&self.draw) {
            v.raw(&mut out);
        }
        out.push_str("\n=== summary: milliseconds as median / p90 / max\n");
        for line in &self.header {
            let _ = writeln!(out, "{line}");
        }
        out.push_str(&self.link_summary());
        for v in &self.variants {
            out.push_str(&v.summary(&self.clock));
        }
        out.push_str(&self.draw_summary());
        for note in &self.notes {
            let _ = writeln!(out, "note: {note}");
        }
        if self.done {
            let _ = writeln!(out, "{}", done_line());
        }
        out
    }

    /// The lines for `display.log`: each setting's total and its parts.
    pub fn short(&self) -> Vec<String> {
        self.variants
            .iter()
            .map(|v| {
                let taps = v.tap_times(&self.clock);
                let part = |f: fn(&TapTimes) -> Option<f64>| {
                    median(&taps.iter().filter_map(f).collect::<Vec<_>>())
                        .map_or_else(|| "-".to_string(), |m| format!("{m:.1}"))
                };
                format!(
                    "measured [{}]: total {} ms (up {}, windows {}, capture {}, send {}, decode {}, show {})",
                    v.setting.name,
                    part(|t| t.total),
                    part(|t| t.up),
                    part(|t| t.inject),
                    part(|t| t.capture),
                    part(|t| t.send),
                    part(|t| t.decode),
                    part(|t| t.show)
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beta_measures_once_and_a_few_times_when_it_does_not_finish() {
        assert_eq!(attempt_now("0.3.19", ""), None);
        assert_eq!(attempt_now("0.3.19-beta.2", ""), Some(1));
        assert_eq!(
            attempt_now("0.3.19-beta.2", "round 1 attempt 1 of x\n"),
            Some(2)
        );
        assert_eq!(
            attempt_now("0.3.19-beta.2", "round 1 attempt 3 of x\n"),
            None
        );
        assert_eq!(
            attempt_now("0.3.19-beta.2", "round 1 attempt 1 of x\ndone round 1\n"),
            None
        );
        // Another round is another measurement
        assert_eq!(
            attempt_now("0.3.19-beta.2", "round 0 attempt 3 of x\ndone round 0\n"),
            Some(1)
        );
        // What the report writes is what is read
        let run = Run {
            attempt: 2,
            ..Run::default()
        };
        assert_eq!(attempt_now("0.3.19-beta.2", &run.report("now")), Some(3));
        let run = Run { done: true, ..run };
        assert_eq!(attempt_now("0.3.19-beta.2", &run.report("now")), None);
    }

    fn pong(sent_us: u64, got_ns: u64, answered_ns: u64) -> Vec<u8> {
        [sent_us, got_ns, answered_ns]
            .iter()
            .flat_map(|v| v.to_be_bytes())
            .collect()
    }

    #[test]
    fn the_clock_is_read_from_the_shortest_round_trip() {
        // The device's clock is 5 s ahead. Both ways take 1 ms; the device waits 2 ms
        let good = parse_pong(&pong(1_000, 5_002_000_000, 5_004_000_000), 5_000).unwrap();
        assert!((good.rtt_us() - 2_000.0).abs() < 0.01);
        let slow = parse_pong(&pong(10_000, 5_018_000_000, 5_018_000_000), 30_000).unwrap();
        let c = calibrate(&[slow, good]).unwrap();
        assert!((c.offset_us - 5_000_000.0).abs() < 0.01);
        assert!((c.error_us - 1_000.0).abs() < 0.01);
        let clock = Clock {
            calibrations: vec![c],
        };
        assert!((clock.pc_us(5_100_000_000) - 100_000.0).abs() < 0.01);
        assert!(calibrate(&[]).is_none());
        assert!(parse_pong(&[0; 10], 0).is_none());
    }

    #[test]
    fn the_drift_between_two_calibrations_is_taken_out() {
        let at = |at_us, offset_us| Calibration {
            at_us,
            offset_us,
            error_us: 0.0,
        };
        let clock = Clock {
            calibrations: vec![at(0, 1_000.0), at(1_000_000, 3_000.0)],
        };
        // Half way the offset is 2 ms
        let pc = clock.pc_us(502_000_000);
        assert!((pc - 500_000.0).abs() < 3.0, "{pc}");
    }

    fn record(seq: u32, base: u64) -> Vec<u8> {
        let mut r = seq.to_be_bytes().to_vec();
        for at in [base, base + 1, base + 2, base + 3] {
            r.extend_from_slice(&at.to_be_bytes());
        }
        r.push(1);
        r
    }

    #[test]
    fn a_report_of_the_device_is_read() {
        let mut frames = vec![1, 3, 0, 2];
        frames.extend(record(0, 100));
        frames.extend(record(1, 200));
        let Some(DeviceReport::Frames { generation, frames }) = parse_report(&frames) else {
            panic!("not frames");
        };
        assert_eq!((generation, frames.len()), (3, 2));
        assert_eq!(
            frames[1],
            DeviceFrame {
                seq: 1,
                recv_ns: 200,
                queued_ns: 201,
                output_ns: 202,
                rendered_ns: 203,
                held: 1
            }
        );
        let mut bulk = vec![2];
        for v in [10u64, 20, 30] {
            bulk.extend_from_slice(&v.to_be_bytes());
        }
        assert_eq!(
            parse_report(&bulk),
            Some(DeviceReport::Bulk {
                bytes: 10,
                first_ns: 20,
                last_ns: 30
            })
        );
        // A count that the bytes do not hold
        assert_eq!(parse_report(&[1, 0, 0, 1, 0]), None);
        assert_eq!(parse_report(&[9]), None);
    }

    #[test]
    fn the_times_of_a_touch_are_after_its_position() {
        let mut payload = vec![1, 0, 0, 1, 0, 2];
        payload.extend_from_slice(&7u64.to_be_bytes());
        payload.extend_from_slice(&9u64.to_be_bytes());
        payload.push(2);
        payload.extend_from_slice(&1000u16.to_be_bytes());
        payload.extend_from_slice(&500u16.to_be_bytes());
        payload.push(1);
        assert_eq!(
            parse_touch_times(&payload),
            Some(TouchTimes {
                event_ns: 7,
                handled_ns: 9,
                tool: 2,
                pressure: 1000,
                tilt: 500,
                unbuffered: true
            })
        );
        assert_eq!(parse_touch_times(&payload[..6]), None);
    }

    #[test]
    fn the_statistics_are_the_middle_the_nine_tenths_and_the_most() {
        let values: Vec<f64> = (1..=11).map(f64::from).collect();
        assert_eq!(
            stats(&values),
            Some(Stats {
                n: 11,
                median: 6.0,
                p90: 10.0,
                max: 11.0
            })
        );
        assert_eq!(show(&[]), "-");
        assert_eq!(show(&[2.0]), "2.0 / 2.0 / 2.0 (n=1)");
    }

    /// A tap sent at 10 ms of the device's clock, which is 1 s ahead of the PC's.
    fn tapped() -> (Variant, Clock) {
        let clock = Clock {
            calibrations: vec![Calibration {
                at_us: 0,
                offset_us: 1_000_000.0,
                error_us: 500.0,
            }],
        };
        let mut v = Variant::new(
            Setting {
                name: "base",
                capture_fps: 60,
                hz: 60,
                flags: 1,
            },
            1,
        );
        v.taps.push(Tap {
            sent_ns: 1_010_000_000,
            recv_us: 12_000,
        });
        v.app_downs_us.push(13_000);
        v.painted_us.push(14_000);
        let frame = |seq, out_us, bytes| Frame {
            seq,
            phase: Phase::Tap,
            bytes,
            key: false,
            time_ms: seq * 10,
            out_us,
            written_us: out_us + 100,
        };
        // A picture of the pointer is not the patch's
        v.frames.push(frame(0, 15_000, 200));
        v.frames.push(frame(1, 34_000, 20_000));
        v.device.insert(
            1,
            DeviceFrame {
                seq: 1,
                recv_ns: 1_037_000_000,
                queued_ns: 1_037_100_000,
                output_ns: 1_045_000_000,
                rendered_ns: 1_060_000_000,
                held: 0,
            },
        );
        (v, clock)
    }

    #[test]
    fn the_way_of_a_tap_is_split_into_its_parts() {
        let (v, clock) = tapped();
        let times = v.tap_times(&clock);
        assert_eq!(
            times,
            vec![TapTimes {
                total: Some(50.0),
                up: Some(2.0),
                inject: Some(1.0),
                capture: Some(20.0),
                send: Some(3.0),
                decode: Some(8.0),
                show: Some(15.0),
                decoded: Some(35.0),
            }]
        );
        let run = Run {
            attempt: 1,
            clock,
            variants: vec![v],
            done: true,
            ..Run::default()
        };
        let report = run.report("now");
        assert!(
            report.contains("total: tap to shown   50.0 / 50.0 / 50.0 (n=1)"),
            "{report}"
        );
        assert!(
            report.contains("up 2.0 + send 3.0 = 5.0 ms of 50.0 ms"),
            "{report}"
        );
        assert!(report.ends_with("done round 1\n"));
        assert!(run.short()[0].starts_with("measured [base]: total 50.0 ms"));
    }

    #[test]
    fn a_picture_that_starts_the_video_is_told() {
        let key = [0, 0, 0, 1, 9, 0x10, 0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x65, 2];
        let delta = [0, 0, 0, 1, 9, 0x30, 0, 0, 1, 0x41, 0, 0, 1, 0x65];
        assert!(is_key(&key));
        assert!(!is_key(&delta));
        assert!(!is_key(&[]));
    }

    #[test]
    fn the_pointer_is_measured_without_painting() {
        let (mut v, _) = tapped();
        v.cursor_moves = vec![100_000, 500_000];
        v.frames.push(Frame {
            seq: 2,
            phase: Phase::Cursor,
            bytes: 100,
            key: false,
            time_ms: 0,
            out_us: 119_000,
            written_us: 119_100,
        });
        // The second move made no picture
        assert_eq!(v.cursor_times(), vec![19.0]);
    }

    #[test]
    fn the_pictures_that_pile_up_are_counted() {
        let (mut v, clock) = tapped();
        v.frames.clear();
        v.device.clear();
        // Three pictures 10 ms apart; the device shows each 25 ms after it left
        for seq in 0..3u32 {
            let out = 100_000 + u64::from(seq) * 10_000;
            v.frames.push(Frame {
                seq,
                phase: Phase::Stream,
                bytes: 10_000,
                key: seq == 0,
                time_ms: seq * 10,
                out_us: out,
                written_us: out,
            });
            let device_ns = (out + 1_000_000) * 1000;
            v.device.insert(
                seq,
                DeviceFrame {
                    seq,
                    recv_ns: device_ns + 2_000_000,
                    queued_ns: device_ns + 2_000_000,
                    output_ns: device_ns + 20_000_000,
                    rendered_ns: device_ns + 25_000_000,
                    held: 0,
                },
            );
        }
        assert!(v.shows());
        v.device.remove(&0);
        v.device.remove(&1);
        assert!(!v.shows());
        v.device.insert(1, DeviceFrame::default());
        assert!(!v.shows());
        for seq in 0..2u32 {
            let out = 100_000 + u64::from(seq) * 10_000;
            let device_ns = (out + 1_000_000) * 1000;
            v.device.insert(
                seq,
                DeviceFrame {
                    seq,
                    recv_ns: device_ns + 2_000_000,
                    queued_ns: device_ns + 2_000_000,
                    output_ns: device_ns + 20_000_000,
                    rendered_ns: device_ns + 25_000_000,
                    held: 0,
                },
            );
        }
        let lines = v.stream_lines(Phase::Stream, &clock);
        assert!(
            lines.contains("sent and not shown yet 1.0 / 2.0 / 2.0 (n=3)"),
            "{lines}"
        );
        assert!(
            lines.contains("send PC->device (USB) 2.0 / 2.0 / 2.0 (n=3)"),
            "{lines}"
        );
        assert!(
            lines.contains("waited in ffmpeg      0.0 / 0.0 / 0.0 (n=3)"),
            "{lines}"
        );
        assert_eq!(v.stream_lines(Phase::Draw, &clock), "    no picture\n");
    }
}
