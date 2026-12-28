//! The wire format between this PC and the device (the Kotlin side is `display/DisplayProtocol.kt`; development/display.md).
//!
//! A frame is `type: u8, length: u32 (big endian), payload`.
//!
//! - device -> PC `HELLO` `[version, landscape: u8]` (landscape: 1 when the screen is wider than it is tall)
//! - device -> PC `ORIENTATION` `[landscape: u8]` (the screen turned: the monitor is made that shape)
//! - PC -> device `CONFIG` `[version, width: u16, height: u16, fps: u8, flags: u8]` (again when the monitor turned,
//!   and when a hidden screen is shown again; flags bit 0: this PC keeps the use while the screen is hidden; bit 1:
//!   this PC takes the pen as `PEN`)
//! - device -> PC `VISIBILITY` `[visible: u8]` (another app came in front of the screen, or it is shown again)
//! - PC -> device `VIDEO` one H.264 access unit (Annex B, starts with an access unit delimiter)
//! - device -> PC `TOUCH` `[action: u8, pointer: u8, x: u16, y: u16]` (x and y: 0..=65535 over the picture)
//! - device -> PC `PEN` `[action: u8, tool: u8, buttons: u8, x: u16, y: u16, pressure: u16, tilt_x: i8, tilt_y: i8]`
//!   (only to a PC that takes it; action 0 down, 1 move, 2 up, 3 cancel, 4 hover, 5 out of range; tool 0 pen, 1
//!   eraser; buttons bit 0 and 1 the side buttons; pressure 0..=65535; tilt in degrees from upright, x to the right
//!   and y to the user). The device sends no finger that comes down while the pen is near, and cancels the ones
//!   that are down when the pen comes down
//! - both ways `PING` (no payload): sent every 2 seconds. A cable that broke can leave a connection that never says
//!   it ended; the one that hears nothing for a few seconds ends it.
//! - device -> PC `INFO` (UTF-8): facts about the device, for the log
//! - measurement only (`measure`): a device that says in `HELLO` that it can be measured gets `SYNC`, `MEASURE` and
//!   `BULK`, answers `PONG` and `REPORT`, and puts its times after the position of a `TOUCH`

use tokio::io::{AsyncRead, AsyncReadExt};

pub const VERSION: u8 = 3;

pub const CONFIG: u8 = 1;
pub const VIDEO: u8 = 2;
pub const HELLO: u8 = 16;
pub const TOUCH: u8 = 17;
pub const ORIENTATION: u8 = 18;
pub const PING: u8 = 19;
pub const VISIBILITY: u8 = 20;
pub const INFO: u8 = 21;
pub const REPORT: u8 = 22;
pub const PONG: u8 = 23;
pub const SYNC: u8 = 24;
pub const MEASURE: u8 = 25;
pub const BULK: u8 = 26;
pub const PEN: u8 = 27;

/// The commands of `MEASURE`.
const MEASURE_TUNE: u8 = 1;
const MEASURE_TAP: u8 = 2;

/// The flags of a tune: what the device does from the next `CONFIG` on.
pub mod tune {
    /// Record the times of the pictures and put the times after the positions of the touches.
    pub const MEASURING: u8 = 1;
    /// Ask for the highest refresh rate of the screen.
    pub const MAX_REFRESH: u8 = 4;
    /// Take the touches at once in every other stroke, so that the two ways can be told apart.
    pub const ALTERNATE_UNBUFFERED: u8 = 8;
}

/// A flag of `CONFIG`. A device of before does not read the byte, and a PC of before does not send it: the device
/// ends the use when it is hidden then, as it did.
const KEEPS_HIDDEN: u8 = 1;
/// A flag of `CONFIG`. A device of before does not look at it and a PC of before does not set it: the pen is a finger
/// then, as it was.
const TAKES_PEN: u8 = 2;

/// How often each end sends a ping, and how long silence is borne before the connection is taken as gone.
pub const PING_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
pub const SILENCE: std::time::Duration = std::time::Duration::from_secs(8);

/// A frame from the device is small (a hello, a touch).
const MAX_FROM_DEVICE: usize = 64 * 1024;

pub fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(kind);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn config(width: u16, height: u16, fps: u8, takes_pen: bool) -> Vec<u8> {
    let mut payload = vec![VERSION];
    payload.extend_from_slice(&width.to_be_bytes());
    payload.extend_from_slice(&height.to_be_bytes());
    payload.push(fps);
    payload.push(KEEPS_HIDDEN | if takes_pen { TAKES_PEN } else { 0 });
    frame(CONFIG, &payload)
}

pub fn video(access_unit: &[u8]) -> Vec<u8> {
    frame(VIDEO, access_unit)
}

pub fn ping() -> Vec<u8> {
    frame(PING, &[])
}

/// A question for the time: `sent` is this PC's clock in microseconds; the device answers with `PONG`.
pub fn sync(sent: u64) -> Vec<u8> {
    frame(SYNC, &sent.to_be_bytes())
}

/// How the device is to do from the next `CONFIG` on (`flags` of [tune]), and the number its records carry.
pub fn measure_tune(flags: u8, generation: u8) -> Vec<u8> {
    frame(MEASURE, &[MEASURE_TUNE, flags, generation])
}

/// The device is to send a touch down at (x, y) and up again, as if a finger had tapped there.
pub fn measure_tap(x: u16, y: u16) -> Vec<u8> {
    let [x0, x1] = x.to_be_bytes();
    let [y0, y1] = y.to_be_bytes();
    frame(MEASURE, &[MEASURE_TAP, x0, x1, y0, y1])
}

/// `size` bytes that the device only takes, to see how fast the line is; `last` marks the end of the run.
pub fn bulk(size: usize, last: bool) -> Vec<u8> {
    let mut payload = vec![0u8; size.max(1)];
    payload[0] = u8::from(last);
    frame(BULK, &payload)
}

/// What the device says first: its version, and whether it is held wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hello {
    pub version: u8,
    pub landscape: bool,
    /// The device can be measured (`measure`); a device of before does not say.
    pub measures: bool,
}

/// The version is the first byte of every version's hello, so a device of another version is told from one that
/// says nothing.
pub fn parse_hello(payload: &[u8]) -> Option<Hello> {
    Some(Hello {
        version: *payload.first()?,
        landscape: payload.get(1) == Some(&1),
        measures: payload.get(2) == Some(&1),
    })
}

/// Whether the screen is held wide now.
pub fn parse_orientation(payload: &[u8]) -> Option<bool> {
    Some(*payload.first()? == 1)
}

/// Whether the screen is in front on the device.
pub fn parse_visibility(payload: &[u8]) -> Option<bool> {
    Some(*payload.first()? == 1)
}

/// The next frame from the device; `None` at the end of the stream.
pub async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0u8; 5];
    match reader.read_exact(&mut head).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let length = u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if length > MAX_FROM_DEVICE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let mut payload = vec![0u8; length];
    match reader.read_exact(&mut payload).await {
        Ok(_) => Ok(Some((head[0], payload))),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        Err(e) => Err(e),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchAction {
    Down,
    Move,
    Up,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Touch {
    pub action: TouchAction,
    pub pointer: u8,
    pub x: u16,
    pub y: u16,
}

pub fn parse_touch(payload: &[u8]) -> Option<Touch> {
    if payload.len() < 6 {
        return None;
    }
    let action = match payload[0] {
        0 => TouchAction::Down,
        1 => TouchAction::Move,
        2 => TouchAction::Up,
        3 => TouchAction::Cancel,
        _ => return None,
    };
    Some(Touch {
        action,
        pointer: payload[1],
        x: u16::from_be_bytes([payload[2], payload[3]]),
        y: u16::from_be_bytes([payload[4], payload[5]]),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PenAction {
    Down,
    Move,
    Up,
    Cancel,
    /// Near the screen, not on it.
    Hover,
    /// Out of the screen's reach.
    Leave,
}

/// A sample of the pen. `x` and `y` are 0..=65535 over the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pen {
    pub action: PenAction,
    /// The other end of the pen (or what the device takes as that).
    pub eraser: bool,
    /// The side buttons.
    pub barrel: bool,
    pub barrel2: bool,
    pub x: u16,
    pub y: u16,
    /// 0..=65535.
    pub pressure: u16,
    /// Degrees from upright, -90..=90: to the right, and to the user.
    pub tilt_x: i8,
    pub tilt_y: i8,
}

pub fn parse_pen(payload: &[u8]) -> Option<Pen> {
    if payload.len() < 11 {
        return None;
    }
    let action = match payload[0] {
        0 => PenAction::Down,
        1 => PenAction::Move,
        2 => PenAction::Up,
        3 => PenAction::Cancel,
        4 => PenAction::Hover,
        5 => PenAction::Leave,
        _ => return None,
    };
    let number = |at: usize| u16::from_be_bytes([payload[at], payload[at + 1]]);
    let tilt = |at: usize| (payload[at] as i8).clamp(-90, 90);
    Some(Pen {
        action,
        eraser: payload[1] == 1,
        barrel: payload[2] & 1 != 0,
        barrel2: payload[2] & 2 != 0,
        x: number(3),
        y: number(5),
        pressure: number(7),
        tilt_x: tilt(9),
        tilt_y: tilt(10),
    })
}

/// The pictures in ffmpeg's FLV output, each as an Annex B access unit. FLV says how long a picture is, so a
/// picture goes out as soon as it is whole, and never before: a raw H.264 stream only shows where the next one
/// starts, and ffmpeg writes a large picture in pieces that can be far apart on a busy PC.
#[derive(Default)]
pub struct Pictures {
    buffer: Vec<u8>,
    /// The header of the file has been passed.
    started: bool,
    /// The bytes of a NAL's length, once the stream has said its configuration (0: the pictures are Annex B).
    length_size: usize,
    /// When ffmpeg took each picture that the last [Pictures::push] gave, in milliseconds of its own clock.
    pub stamps: Vec<u32>,
}

/// FLV's header and the size of the tag before the first one, the header of a tag, the size after it.
const FLV_HEADER: usize = 13;
const TAG_HEADER: usize = 11;
const TAG_TRAILER: usize = 4;
const TAG_VIDEO: u8 = 9;

impl Pictures {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next bytes of the stream; the pictures that are complete now.
    pub fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.buffer.extend_from_slice(data);
        self.stamps.clear();
        let mut at = 0;
        let mut pictures = Vec::new();
        if !self.started {
            if self.buffer.len() < FLV_HEADER {
                return pictures;
            }
            self.started = true;
            at = FLV_HEADER;
        }
        while let Some(head) = self.buffer.get(at..at + TAG_HEADER) {
            let size = u32::from_be_bytes([0, head[1], head[2], head[3]]) as usize;
            let kind = head[0];
            let start = at + TAG_HEADER;
            if self.buffer.len() < start + size + TAG_TRAILER {
                break;
            }
            let body = &self.buffer[start..start + size];
            // A tag's time: 24 bits, then the 8 above them
            let stamp = u32::from_be_bytes([head[7], head[4], head[5], head[6]]);
            // A video tag: the codec, what the packet is, the composition time, the packet
            if kind == TAG_VIDEO && body.len() > 5 {
                let packet = &body[5..];
                match body[1] {
                    // The configuration (`AVCDecoderConfigurationRecord`); the parameter sets are in the key
                    // frames too (`dump_extra`)
                    0 if packet.len() > 4 && packet[0] == 1 => {
                        self.length_size = usize::from(packet[4] & 3) + 1;
                    }
                    1 => {
                        pictures.push(if self.length_size == 0 {
                            packet.to_vec()
                        } else {
                            annex_b(packet, self.length_size)
                        });
                        self.stamps.push(stamp);
                    }
                    _ => {}
                }
            }
            at = start + size + TAG_TRAILER;
        }
        self.buffer.drain(..at);
        pictures
    }
}

/// The NAL units that each follow their length, with start codes instead.
fn annex_b(mut packet: &[u8], length_size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(packet.len() + 16);
    while packet.len() >= length_size {
        let (head, rest) = packet.split_at(length_size);
        let length = head.iter().fold(0usize, |n, b| (n << 8) | usize::from(*b));
        let (nal, rest) = rest.split_at(length.min(rest.len()));
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(nal);
        packet = rest;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flv_header() -> Vec<u8> {
        vec![b'F', b'L', b'V', 1, 1, 0, 0, 0, 9, 0, 0, 0, 0]
    }

    fn tag(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut t = vec![kind];
        t.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
        t.extend_from_slice(&[0; 7]);
        t.extend_from_slice(body);
        t.extend_from_slice(&(body.len() as u32 + 11).to_be_bytes());
        t
    }

    fn config_tag() -> Vec<u8> {
        tag(9, &[0x17, 0, 0, 0, 0, 1, 0x42, 0xc0, 0x1e, 0xff, 0xe1, 0])
    }

    /// A video tag of a picture with an access unit delimiter and one slice.
    fn picture(slice: u8) -> Vec<u8> {
        tag(
            9,
            &[
                0x27, 1, 0, 0, 0, 0, 0, 0, 2, 0x09, 0x10, 0, 0, 0, 2, 0x41, slice,
            ],
        )
    }

    fn expected(slice: u8) -> Vec<u8> {
        vec![0, 0, 0, 1, 0x09, 0x10, 0, 0, 0, 1, 0x41, slice]
    }

    #[test]
    fn a_frame_is_a_type_a_length_and_the_payload() {
        assert_eq!(frame(VIDEO, &[1, 2, 3]), vec![2, 0, 0, 0, 3, 1, 2, 3]);
    }

    #[test]
    fn the_config_carries_the_version_the_size_and_the_rate() {
        assert_eq!(
            config(2560, 1600, 60, false),
            vec![1, 0, 0, 0, 7, 3, 0x0a, 0x00, 0x06, 0x40, 60, 1]
        );
        assert_eq!(config(2560, 1600, 60, true).last(), Some(&3));
    }

    #[test]
    fn a_pen_is_eleven_bytes() {
        assert_eq!(PEN, 27);
        assert_eq!(
            parse_pen(&[0, 1, 2, 0x12, 0x34, 0x56, 0x78, 0xff, 0xff, 30, 0xec]),
            Some(Pen {
                action: PenAction::Down,
                eraser: true,
                barrel: false,
                barrel2: true,
                x: 0x1234,
                y: 0x5678,
                pressure: 65535,
                tilt_x: 30,
                tilt_y: -20,
            })
        );
        let tilted = parse_pen(&[4, 0, 1, 0, 0, 0, 0, 0, 0, 127, 0x80]).unwrap();
        assert_eq!(
            (tilted.action, tilted.barrel, tilted.tilt_x, tilted.tilt_y),
            (PenAction::Hover, true, 90, -90)
        );
        assert_eq!(parse_pen(&[6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(parse_pen(&[0; 10]), None);
    }

    #[test]
    fn a_ping_is_a_frame_without_a_payload() {
        assert_eq!(ping(), vec![19, 0, 0, 0, 0]);
    }

    #[test]
    fn the_hello_says_the_version_and_the_way_up() {
        let hello = |version, landscape, measures| {
            Some(Hello {
                version,
                landscape,
                measures,
            })
        };
        assert_eq!(parse_hello(&[3, 1]), hello(3, true, false));
        assert_eq!(parse_hello(&[3, 0]), hello(3, false, false));
        assert_eq!(parse_hello(&[3, 0, 1]), hello(3, false, true));
        // An older device says only its version: it is still known for what it is
        assert_eq!(parse_hello(&[1]), hello(1, false, false));
        assert_eq!(parse_hello(&[]), None);
    }

    #[test]
    fn an_orientation_is_one_byte() {
        assert_eq!(parse_orientation(&[1]), Some(true));
        assert_eq!(parse_orientation(&[0]), Some(false));
        assert_eq!(parse_orientation(&[]), None);
        assert_eq!(ORIENTATION, 18);
    }

    #[test]
    fn a_visibility_is_one_byte() {
        assert_eq!(parse_visibility(&[1]), Some(true));
        assert_eq!(parse_visibility(&[0]), Some(false));
        assert_eq!(parse_visibility(&[]), None);
        assert_eq!(VISIBILITY, 20);
    }

    #[tokio::test]
    async fn reads_frames_and_ends_at_the_end_of_the_stream() {
        let mut bytes = frame(HELLO, &[1]);
        bytes.extend(frame(TOUCH, &[0, 0, 0, 1, 0, 2]));
        let mut reader = &bytes[..];
        assert_eq!(
            read_frame(&mut reader).await.unwrap(),
            Some((HELLO, vec![1]))
        );
        let (kind, payload) = read_frame(&mut reader).await.unwrap().unwrap();
        assert_eq!(kind, TOUCH);
        assert_eq!(
            parse_touch(&payload),
            Some(Touch {
                action: TouchAction::Down,
                pointer: 0,
                x: 1,
                y: 2
            })
        );
        assert_eq!(read_frame(&mut reader).await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_cut_off_frame_is_the_end_and_a_huge_one_is_an_error() {
        let cut = frame(TOUCH, &[0, 0, 0, 1, 0, 2]);
        let mut reader = &cut[..8];
        assert_eq!(read_frame(&mut reader).await.unwrap(), None);
        let huge = [TOUCH, 0x7f, 0, 0, 0];
        let mut reader = &huge[..];
        assert!(read_frame(&mut reader).await.is_err());
    }

    #[test]
    fn a_touch_needs_a_known_action_and_six_bytes() {
        assert_eq!(parse_touch(&[1, 0, 0, 0]), None);
        assert_eq!(parse_touch(&[9, 0, 0, 0, 0, 0]), None);
        let touch = parse_touch(&[2, 1, 0xff, 0xff, 0x80, 0x00]).unwrap();
        assert_eq!(touch.action, TouchAction::Up);
        assert_eq!((touch.pointer, touch.x, touch.y), (1, 65535, 32768));
    }

    #[test]
    fn a_picture_comes_out_as_soon_as_it_is_whole() {
        let mut stream = flv_header();
        stream.extend(tag(18, &[1, 2, 3]));
        stream.extend(config_tag());
        stream.extend(picture(1));
        stream.extend(picture(2));
        let mut pictures = Pictures::new();
        assert_eq!(
            pictures.push(&stream),
            vec![expected(1), expected(2)]
        );
        // The end of the stream is not a picture
        assert!(pictures.push(&tag(9, &[0x17, 2, 0, 0, 0])).is_empty());
    }

    #[test]
    fn each_picture_comes_with_its_time() {
        let mut late = picture(2);
        // 0x01020304 ms: the 24 low bits, then the 8 above them
        late[4..8].copy_from_slice(&[2, 3, 4, 1]);
        let mut stream = flv_header();
        stream.extend(config_tag());
        stream.extend(picture(1));
        stream.extend(late);
        let mut pictures = Pictures::new();
        pictures.push(&stream);
        assert_eq!(pictures.stamps, vec![0, 0x0102_0304]);
        pictures.push(&[]);
        assert!(pictures.stamps.is_empty());
    }

    #[test]
    fn a_picture_in_pieces_is_not_cut_short() {
        let mut stream = flv_header();
        stream.extend(config_tag());
        stream.extend(picture(1));
        stream.extend(picture(2));
        let mut pictures = Pictures::new();
        let mut out = Vec::new();
        for piece in stream.chunks(3) {
            out.extend(pictures.push(piece));
        }
        assert_eq!(out, vec![expected(1), expected(2)]);
    }

    #[test]
    fn without_a_configuration_a_picture_is_taken_as_it_is() {
        let unit = [0, 0, 0, 1, 0x09, 0x10];
        let mut body = vec![0x17, 1, 0, 0, 0];
        body.extend_from_slice(&unit);
        let mut stream = flv_header();
        stream.extend(tag(9, &body));
        assert_eq!(Pictures::new().push(&stream), vec![unit.to_vec()]);
    }

    #[test]
    fn the_frames_of_the_measurement() {
        assert_eq!(
            sync(1),
            [vec![24, 0, 0, 0, 8], vec![0, 0, 0, 0, 0, 0, 0, 1]].concat()
        );
        assert_eq!(
            measure_tune(tune::MEASURING, 2),
            vec![25, 0, 0, 0, 3, 1, 1, 2]
        );
        assert_eq!(
            measure_tap(0x0102, 0x0304),
            vec![25, 0, 0, 0, 5, 2, 1, 2, 3, 4]
        );
        assert_eq!(bulk(3, true), vec![26, 0, 0, 0, 3, 1, 0, 0]);
    }
}
