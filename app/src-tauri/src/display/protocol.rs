//! The wire format between this PC and the device (the Kotlin side is `display/DisplayProtocol.kt`; development/display.md).
//!
//! A frame is `type: u8, length: u32 (big endian), payload`.
//!
//! - device -> PC `HELLO` `[version, landscape: u8]` (landscape: 1 when the screen is wider than it is tall)
//! - device -> PC `ORIENTATION` `[landscape: u8]` (the screen turned: the monitor is made that shape)
//! - PC -> device `CONFIG` `[version, width: u16, height: u16, fps: u8]` (again when the monitor turned)
//! - PC -> device `VIDEO` one H.264 access unit (Annex B, starts with an access unit delimiter)
//! - device -> PC `TOUCH` `[action: u8, pointer: u8, x: u16, y: u16]` (x and y: 0..=65535 over the picture)
//! - both ways `PING` (no payload): sent every 2 seconds. A cable that broke can leave a connection that never says
//!   it ended; the one that hears nothing for a few seconds ends it.

use tokio::io::{AsyncRead, AsyncReadExt};

pub const VERSION: u8 = 3;

pub const CONFIG: u8 = 1;
pub const VIDEO: u8 = 2;
pub const HELLO: u8 = 16;
pub const TOUCH: u8 = 17;
pub const ORIENTATION: u8 = 18;
pub const PING: u8 = 19;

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

pub fn config(width: u16, height: u16, fps: u8) -> Vec<u8> {
    let mut payload = vec![VERSION];
    payload.extend_from_slice(&width.to_be_bytes());
    payload.extend_from_slice(&height.to_be_bytes());
    payload.push(fps);
    frame(CONFIG, &payload)
}

pub fn video(access_unit: &[u8]) -> Vec<u8> {
    frame(VIDEO, access_unit)
}

pub fn ping() -> Vec<u8> {
    frame(PING, &[])
}

/// What the device says first: its version, and whether it is held wide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hello {
    pub version: u8,
    pub landscape: bool,
}

/// The version is the first byte of every version's hello, so a device of another version is told from one that
/// says nothing.
pub fn parse_hello(payload: &[u8]) -> Option<Hello> {
    Some(Hello {
        version: *payload.first()?,
        landscape: payload.get(1) == Some(&1),
    })
}

/// Whether the screen is held wide now.
pub fn parse_orientation(payload: &[u8]) -> Option<bool> {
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

/// Cuts a raw H.264 stream (Annex B) into access units. ffmpeg puts an access unit delimiter (NAL type 9) at
/// the start of each one (`h264_metadata=aud=insert`), and a delimiter is where the next unit starts.
#[derive(Default)]
pub struct AccessUnits {
    buffer: Vec<u8>,
}

/// A unit that never ends would fill the memory: this is far beyond any real picture.
const MAX_UNIT: usize = 32 * 1024 * 1024;

impl AccessUnits {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next bytes of the stream; the units that are complete now.
    pub fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.buffer.extend_from_slice(data);
        let starts = boundaries(&self.buffer);
        let Some(&last) = starts.last() else {
            if self.buffer.len() > MAX_UNIT {
                self.buffer.clear();
            }
            return Vec::new();
        };
        let units = starts
            .windows(2)
            .map(|pair| self.buffer[pair[0]..pair[1]].to_vec())
            .collect();
        self.buffer.drain(..last);
        units
    }

    /// Whether a unit is held back (it starts with a delimiter, and the next one has not come).
    pub fn has_pending(&self) -> bool {
        !boundaries(&self.buffer).is_empty()
    }

    /// The unit that is held back, when the stream is quiet: ffmpeg writes a picture whole, so what is there when
    /// nothing comes for a moment is the whole of it. Without this the last picture of a change waits for the next
    /// change.
    pub fn finish(&mut self) -> Option<Vec<u8>> {
        let start = *boundaries(&self.buffer).first()?;
        let unit = self.buffer.split_off(start);
        self.buffer.clear();
        Some(unit)
    }
}

/// Where the access units start: at an access unit delimiter's start code (with its leading zero byte, if any).
fn boundaries(data: &[u8]) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 < data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            if data[i + 3] & 0x1f == 9 {
                starts.push(if i > 0 && data[i - 1] == 0 { i - 1 } else { i });
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUD: [u8; 6] = [0, 0, 0, 1, 0x09, 0x10];

    fn unit(tag: u8) -> Vec<u8> {
        let mut u = AUD.to_vec();
        u.extend_from_slice(&[0, 0, 1, 0x41, tag, tag]);
        u
    }

    #[test]
    fn a_frame_is_a_type_a_length_and_the_payload() {
        assert_eq!(frame(VIDEO, &[1, 2, 3]), vec![2, 0, 0, 0, 3, 1, 2, 3]);
    }

    #[test]
    fn the_config_carries_the_version_the_size_and_the_rate() {
        assert_eq!(
            config(2560, 1600, 60),
            vec![1, 0, 0, 0, 6, 3, 0x0a, 0x00, 0x06, 0x40, 60]
        );
    }

    #[test]
    fn a_ping_is_a_frame_without_a_payload() {
        assert_eq!(ping(), vec![19, 0, 0, 0, 0]);
    }

    #[test]
    fn the_hello_says_the_version_and_the_way_up() {
        assert_eq!(
            parse_hello(&[3, 1]),
            Some(Hello {
                version: 3,
                landscape: true
            })
        );
        assert_eq!(
            parse_hello(&[3, 0]),
            Some(Hello {
                version: 3,
                landscape: false
            })
        );
        // An older device says only its version: it is still known for what it is
        assert_eq!(
            parse_hello(&[1]),
            Some(Hello {
                version: 1,
                landscape: false
            })
        );
        assert_eq!(parse_hello(&[]), None);
    }

    #[test]
    fn an_orientation_is_one_byte() {
        assert_eq!(parse_orientation(&[1]), Some(true));
        assert_eq!(parse_orientation(&[0]), Some(false));
        assert_eq!(parse_orientation(&[]), None);
        assert_eq!(ORIENTATION, 18);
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
    fn cuts_the_stream_at_each_delimiter() {
        let mut stream = unit(1);
        stream.extend(unit(2));
        stream.extend(unit(3));
        let mut cutter = AccessUnits::new();
        let units = cutter.push(&stream);
        // The last one may go on: it is held back until the next delimiter
        assert_eq!(units, vec![unit(1), unit(2)]);
        let more = cutter.push(&unit(4));
        assert_eq!(more, vec![unit(3)]);
    }

    #[test]
    fn a_unit_that_arrives_in_pieces_is_whole_when_it_comes_out() {
        let mut stream = unit(1);
        stream.extend(unit(2));
        stream.extend(unit(3));
        let mut cutter = AccessUnits::new();
        let mut units = Vec::new();
        for piece in stream.chunks(3) {
            units.extend(cutter.push(piece));
        }
        assert_eq!(units, vec![unit(1), unit(2)]);
    }

    #[test]
    fn a_three_byte_start_code_and_bytes_before_the_first_delimiter_are_handled() {
        let mut stream = vec![9, 9, 9];
        stream.extend_from_slice(&[0, 0, 1, 0x09, 0x10, 0, 0, 1, 0x65, 7]);
        stream.extend_from_slice(&[0, 0, 1, 0x09, 0x30, 0, 0, 1, 0x41, 8]);
        stream.extend_from_slice(&[0, 0, 1, 0x09, 0x30]);
        let mut cutter = AccessUnits::new();
        let units = cutter.push(&stream);
        assert_eq!(units.len(), 2);
        assert_eq!(units[0], vec![0, 0, 1, 0x09, 0x10, 0, 0, 1, 0x65, 7]);
        assert_eq!(units[1], vec![0, 0, 1, 0x09, 0x30, 0, 0, 1, 0x41, 8]);
    }

    #[test]
    fn the_unit_that_is_held_comes_out_when_the_stream_is_quiet() {
        let mut stream = unit(1);
        stream.extend(unit(2));
        let mut cutter = AccessUnits::new();
        assert!(!cutter.has_pending());
        assert_eq!(cutter.push(&stream), vec![unit(1)]);
        assert!(cutter.has_pending());
        assert_eq!(cutter.finish(), Some(unit(2)));
        // Nothing is left, and the next picture starts the count again
        assert!(!cutter.has_pending());
        assert_eq!(cutter.finish(), None);
        assert!(cutter.push(&unit(3)).is_empty());
        assert_eq!(cutter.finish(), Some(unit(3)));
    }

    #[test]
    fn bytes_without_a_delimiter_are_not_a_unit() {
        let mut cutter = AccessUnits::new();
        cutter.push(&[0, 0, 1, 0x65, 1, 2]);
        assert!(!cutter.has_pending());
        assert_eq!(cutter.finish(), None);
    }

    #[test]
    fn a_stream_without_a_delimiter_is_held() {
        let mut cutter = AccessUnits::new();
        assert!(cutter.push(&[0, 0, 1, 0x65, 1, 2, 3]).is_empty());
        assert!(cutter.push(&[4, 5]).is_empty());
    }
}
