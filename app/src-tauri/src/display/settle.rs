//! When the picture stops changing, the last one is made again a few times (development/display.md).
//!
//! Only what changed is taken and encoded, so the picture that stays on the device is the last of the motion, as
//! coarse as the bitrate left it. Painting on the virtual monitor (`repaint`) makes the capture give the same
//! screen again, and the encoder spends what it has on making it sharp. It is done a few times and then not again
//! until something large changes: a still screen costs nothing.

use std::time::{Duration, Instant};

/// How long nothing has to change before the screen is painted again.
const STILL: Duration = Duration::from_millis(200);

/// How many times it is painted, and how far apart.
pub const REPAINTS: u32 = 8;
pub const BETWEEN: Duration = Duration::from_millis(40);

/// The pictures of the painting come within this: they are not a change of their own.
const BURST: Duration = Duration::from_millis(600);

pub struct Settle {
    /// A picture of at least this many bytes may have been left coarse. A blinking caret or a letter typed is far
    /// below it, and nothing is painted for those.
    large: usize,
    /// When the last picture came, when the screen is to be painted after it.
    changed: Option<Instant>,
    /// The end of the burst that is going, and the pictures that came in it.
    burst: Option<(Instant, u32)>,
    /// For the log: the bursts, and the pictures that came in them.
    pub bursts: u32,
    pub came: u32,
}

impl Settle {
    /// For a stream of `kbps` at `fps` pictures a second.
    pub fn new(kbps: u32, fps: u32) -> Self {
        Self {
            large: (kbps as usize * 1000 / 8) / fps.max(1) as usize / 8,
            changed: None,
            burst: None,
            bursts: 0,
            came: 0,
        }
    }

    /// A picture of `length` bytes went to the device.
    pub fn picture(&mut self, now: Instant, length: usize) {
        if let Some((_, pictures)) = &mut self.burst {
            *pictures += 1;
            self.came += 1;
        } else if length >= self.large || self.changed.is_some() {
            self.changed = Some(now);
        }
    }

    /// When [Settle::fire] is to be called next.
    pub fn due(&self) -> Option<Instant> {
        match self.burst {
            Some((end, _)) => Some(end),
            None => self.changed.map(|at| at + STILL),
        }
    }

    /// The time of [Settle::due] has come: whether the screen is to be painted now.
    pub fn fire(&mut self, now: Instant) -> bool {
        match self.due() {
            Some(at) if now >= at => {}
            _ => return false,
        }
        if let Some((_, pictures)) = self.burst.take() {
            // More than the painting makes: something else changed meanwhile, and it may be coarse too
            if pictures > REPAINTS + 1 {
                self.changed = Some(now);
            }
            return false;
        }
        self.changed = None;
        self.burst = Some((now + BURST, 0));
        self.bursts += 1;
        true
    }

    /// The capture stopped or started again: what was waited for is gone.
    pub fn reset(&mut self) {
        self.changed = None;
        self.burst = None;
    }
}

/// How long no picture has to come after the pen for [Flush] to paint.
const PEN_STILL: Duration = Duration::from_millis(60);

/// A pen moves the pointer more often than pictures are taken (`encoder`'s cap), so the last change of the desktop
/// may have been left out. Once the pictures stop after the pen moved, the screen is painted once, and the capture
/// takes what is there.
#[derive(Default)]
pub struct Flush {
    /// The pen's samples at the last painting.
    painted: u64,
    /// When a picture last came, or the screen was last painted.
    last: Option<Instant>,
}

impl Flush {
    pub fn picture(&mut self, now: Instant) {
        self.last = Some(now);
    }

    /// When [Flush::fire] is to be called next, with `samples` of the pen so far.
    pub fn due(&self, samples: u64) -> Option<Instant> {
        (samples != self.painted)
            .then(|| self.last.map(|at| at + PEN_STILL))
            .flatten()
    }

    /// Whether the screen is to be painted now.
    pub fn fire(&mut self, now: Instant, samples: u64) -> bool {
        match self.due(samples) {
            Some(at) if now >= at => {
                self.painted = samples;
                self.last = Some(now);
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn settle() -> Settle {
        // 24000 kbit/s at 60 fps: a picture is 50000 bytes, large from 6250
        Settle::new(24_000, 60)
    }

    #[test]
    fn a_large_change_is_painted_once_when_it_stops() {
        let start = Instant::now();
        let mut s = settle();
        s.picture(start, 40_000);
        s.picture(start + ms(16), 500);
        assert_eq!(s.due(), Some(start + ms(216)));
        assert!(!s.fire(start + ms(100)));
        assert!(s.fire(start + ms(216)));
        for i in 0..u64::from(REPAINTS) {
            s.picture(start + ms(220 + i * 40), 30_000);
        }
        assert!(!s.fire(start + ms(816)));
        // Nothing more: the still screen costs nothing
        assert_eq!(s.due(), None);
        assert_eq!((s.bursts, s.came), (1, REPAINTS));
    }

    #[test]
    fn small_changes_are_not_painted() {
        let mut s = settle();
        s.picture(Instant::now(), 800);
        assert_eq!(s.due(), None);
    }

    #[test]
    fn a_change_during_the_painting_is_painted_again() {
        let start = Instant::now();
        let mut s = settle();
        s.picture(start, 40_000);
        assert!(s.fire(start + ms(200)));
        for i in 0..30 {
            s.picture(start + ms(210 + i * 16), 40_000);
        }
        assert!(!s.fire(start + ms(800)));
        assert!(s.fire(start + ms(1000)));
    }

    #[test]
    fn the_screen_is_painted_once_after_the_pen_and_its_pictures_stop() {
        let start = Instant::now();
        let mut f = Flush::default();
        f.picture(start);
        // No pen: nothing is painted
        assert_eq!(f.due(0), None);
        f.picture(start + ms(8));
        assert_eq!(f.due(3), Some(start + ms(68)));
        assert!(!f.fire(start + ms(40), 3));
        assert!(f.fire(start + ms(68), 3));
        // The painting's own picture asks for no other one
        f.picture(start + ms(80));
        assert_eq!(f.due(3), None);
        // The pen moves again
        assert_eq!(f.due(4), Some(start + ms(140)));
    }

    #[test]
    fn a_pen_without_pictures_does_not_paint_again_and_again_at_once() {
        let start = Instant::now();
        let mut f = Flush::default();
        f.picture(start);
        assert!(f.fire(start + ms(100), 1));
        assert!(!f.fire(start + ms(104), 2));
        assert!(f.fire(start + ms(160), 2));
    }

    #[test]
    fn nothing_is_waited_for_after_a_reset() {
        let mut s = settle();
        s.picture(Instant::now(), 40_000);
        s.reset();
        assert_eq!(s.due(), None);
    }
}
