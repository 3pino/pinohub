//! What the log says of a pen that lags (development/display.md): how long its samples wait in this PC before Windows
//! has them, how many pictures the capture gives, how far they are behind on their way here, and when they were
//! furthest behind. A line at most every [EVERY], only for a time in which the pen was used.

use std::time::{Duration, Instant};

/// The time that one line is of.
pub const EVERY: Duration = Duration::from_secs(10);

/// A picture that comes this much later than the quickest one is late: the line is seen to lag.
const LATE_MS: u32 = 50;

/// With no picture for this long, the screen had stood still.
const STILL_MS: u32 = 200;

/// The median and the largest of `values` in milliseconds.
fn spread(mut values: Vec<u32>) -> (f64, f64) {
    values.sort_unstable();
    let ms = |us: Option<&u32>| f64::from(us.copied().unwrap_or(0)) / 1000.0;
    (ms(values.get(values.len() / 2)), ms(values.last()))
}

/// The pen's samples that Windows was given.
#[derive(Debug, Default)]
pub struct PenDelay {
    /// From the reading of a sample to Windows having it, in microseconds.
    took: Vec<u32>,
    /// The longest of that which was Windows' own call.
    called: Duration,
    /// How many were behind one, at most.
    waiting: usize,
}

impl PenDelay {
    /// A sample was given to Windows `took` after it was read, in a call of `called`, with `waiting` more behind it.
    pub fn sample(&mut self, took: Duration, called: Duration, waiting: usize) {
        self.took.push(took.as_micros().min(u32::MAX.into()) as u32);
        self.called = self.called.max(called);
        self.waiting = self.waiting.max(waiting);
    }
}

/// When one picture was taken and came.
#[derive(Debug, Clone, Copy)]
struct Came {
    /// When it came less its stamp, in milliseconds.
    after: i64,
    stamp: u32,
    /// How long the screen had stood still before the pictures that it is one of, and how long after their first one
    /// it was taken.
    still: u32,
    since: u32,
}

/// The times that pictures in a row were late, and the worst of them: what tells a capture that starts again after a
/// still screen from a stall while it goes.
fn late(came: &[Came], quickest: i64) -> Option<String> {
    let behind = |c: &Came| (c.after - quickest).clamp(0, u32::MAX.into()) as u32;
    let runs: Vec<&[Came]> = came
        .split(|c| behind(c) <= LATE_MS)
        .filter(|run| !run.is_empty())
        .collect();
    let (run, worst) = runs
        .iter()
        .map(|run| (run, run.iter().map(behind).max().unwrap_or(0)))
        .max_by_key(|(_, worst)| *worst)?;
    let (first, last) = (run.first()?, run.last()?);
    Some(format!(
        ", over {LATE_MS} ms behind {} times, the worst {worst} ms: {} pictures in a row taken over {} ms, {} ms after \
         the screen moved again from {} ms still",
        runs.len(),
        run.len(),
        last.stamp.saturating_sub(first.stamp),
        first.since,
        first.still
    ))
}

/// The pictures of the captures.
#[derive(Debug)]
pub struct PictureDelay {
    /// When the capture started, and the least time since then that a picture came after its own stamp (the
    /// capture's clock starts at its first picture): the quickest way from the capture to here.
    start: Instant,
    quickest: Option<i64>,
    came: Vec<Came>,
    /// The stamp of the last picture, and of the first one since the screen last stood still, with how long it did.
    last: Option<u32>,
    moved: (u32, u32),
    pictures: u32,
    /// The second that is being counted, and the pictures in it.
    second: Option<(Instant, u32)>,
    most: u32,
    /// The longest a picture took to be given to the connection.
    sending: Duration,
}

impl PictureDelay {
    pub fn new(now: Instant) -> Self {
        Self {
            start: now,
            quickest: None,
            came: Vec::new(),
            last: None,
            moved: (0, 0),
            pictures: 0,
            second: None,
            most: 0,
            sending: Duration::ZERO,
        }
    }

    /// Another capture: its stamps start again.
    pub fn restart(&mut self, now: Instant) {
        self.start = now;
        self.quickest = None;
        self.came.clear();
        self.last = None;
        self.moved = (0, 0);
    }

    /// A picture came from the capture at `now` with `stamp` (milliseconds; none from a capture that has none), and
    /// was given to the connection in `sending`.
    pub fn picture(&mut self, now: Instant, stamp: Option<u32>, sending: Duration) {
        self.pictures += 1;
        match &mut self.second {
            Some((from, n)) if now.duration_since(*from) < Duration::from_secs(1) => *n += 1,
            second => *second = Some((now, 1)),
        }
        self.most = self.most.max(self.second.map_or(0, |s| s.1));
        self.sending = self.sending.max(sending);
        if let Some(stamp) = stamp {
            let after = now.duration_since(self.start).as_millis() as i64 - i64::from(stamp);
            self.quickest = Some(self.quickest.map_or(after, |q| q.min(after)));
            if let Some(last) = self.last {
                let gap = stamp.saturating_sub(last);
                if gap >= STILL_MS {
                    self.moved = (stamp, gap);
                }
            }
            self.last = Some(stamp);
            self.came.push(Came {
                after,
                stamp,
                still: self.moved.1,
                since: stamp.saturating_sub(self.moved.0),
            });
        }
    }

    /// The line of the `over` that ends now, when the pen was used in it; what was counted is gone either way.
    pub fn line(&mut self, pen: PenDelay, over: Duration) -> Option<String> {
        let came = std::mem::take(&mut self.came);
        let pictures = std::mem::take(&mut self.pictures);
        let most = std::mem::take(&mut self.most);
        let sending = std::mem::take(&mut self.sending);
        self.second = None;
        if pen.took.is_empty() {
            return None;
        }
        let samples = pen.took.len();
        let (median, max) = spread(pen.took);
        let mut line = format!(
            "pen delay over {:.0} s: {samples} samples, read to Windows median {median:.1} ms, max {max:.1} ms (in \
             Windows' call at most {:.1} ms), at most {} waiting; pictures {pictures}, at most {most} in a second",
            over.as_secs_f64(),
            pen.called.as_secs_f64() * 1000.0,
            pen.waiting
        );
        if let Some(quickest) = self.quickest.filter(|_| !came.is_empty()) {
            let behind = came
                .iter()
                .map(|c| ((c.after - quickest).max(0) * 1000).min(u32::MAX.into()) as u32)
                .collect();
            let (median, max) = spread(behind);
            line.push_str(&format!(
                ", behind the quickest median {median:.0} ms, max {max:.0} ms"
            ));
            line.extend(late(&came, quickest));
        }
        line.push_str(&format!(
            ", sending max {:.1} ms",
            sending.as_secs_f64() * 1000.0
        ));
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_line_says_how_far_behind_the_quickest_the_pictures_came() {
        let start = Instant::now();
        let mut pictures = PictureDelay::new(start);
        // Stamps 0, 8, 16, 24: the second picture was the quickest, the last one 40 ms behind it
        pictures.picture(start + ms(30), Some(0), ms(1));
        pictures.picture(start + ms(28), Some(8), ms(2));
        pictures.picture(start + ms(36), Some(16), ms(0));
        pictures.picture(start + ms(84), Some(24), ms(0));
        let mut pen = PenDelay::default();
        pen.sample(Duration::from_micros(200), Duration::from_micros(100), 0);
        pen.sample(Duration::from_micros(300), Duration::from_micros(200), 2);
        pen.sample(
            Duration::from_micros(3_000),
            Duration::from_micros(2_500),
            1,
        );
        assert_eq!(
            pictures.line(pen, EVERY).as_deref(),
            Some(
                "pen delay over 10 s: 3 samples, read to Windows median 0.3 ms, max 3.0 ms (in Windows' call at most \
                 2.5 ms), at most 2 waiting; pictures 4, at most 4 in a second, behind the quickest median 10 ms, max \
                 40 ms, sending max 2.0 ms"
            )
        );
    }

    #[test]
    fn the_line_says_when_pictures_were_furthest_behind() {
        let start = Instant::now();
        let mut pictures = PictureDelay::new(start);
        // On time, then a still screen of 992 ms, then pictures that fall behind: 60, 120 and 80 ms. Later one of 51
        for (came, stamp) in [
            (8, 8),
            (1000, 1000),
            (1068, 1008),
            (1136, 1016),
            (1104, 1024),
            (1040, 1032),
            (1091, 1040),
        ] {
            pictures.picture(start + ms(came), Some(stamp), ms(0));
        }
        let mut pen = PenDelay::default();
        pen.sample(ms(1), ms(0), 0);
        let line = pictures.line(pen, EVERY).unwrap();
        assert!(
            line.contains(
                ", over 50 ms behind 2 times, the worst 120 ms: 3 pictures in a row taken over 16 ms, 8 ms after the \
                 screen moved again from 992 ms still,"
            ),
            "{line}"
        );
    }

    #[test]
    fn nothing_is_said_of_a_time_without_the_pen_and_its_pictures_are_not_counted_later() {
        let start = Instant::now();
        let mut pictures = PictureDelay::new(start);
        pictures.picture(start, None, ms(0));
        assert_eq!(pictures.line(PenDelay::default(), EVERY), None);
        let mut pen = PenDelay::default();
        pen.sample(ms(1), ms(0), 0);
        assert_eq!(
            pictures.line(pen, EVERY).as_deref(),
            Some(
                "pen delay over 10 s: 1 samples, read to Windows median 1.0 ms, max 1.0 ms (in Windows' call at most \
                 0.0 ms), at most 0 waiting; pictures 0, at most 0 in a second, sending max 0.0 ms"
            )
        );
    }

    #[test]
    fn a_second_holds_the_pictures_of_a_second() {
        let start = Instant::now();
        let mut pictures = PictureDelay::new(start);
        for i in 0..250 {
            pictures.picture(start + ms(i * 10), None, ms(0));
        }
        let mut pen = PenDelay::default();
        pen.sample(ms(1), ms(0), 0);
        let line = pictures.line(pen, ms(2500)).unwrap();
        assert!(
            line.contains("pictures 250, at most 100 in a second"),
            "{line}"
        );
    }
}
