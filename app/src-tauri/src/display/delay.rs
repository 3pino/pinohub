//! What the log says of a pen that lags (development/display.md): how long its samples wait in this PC before Windows
//! has them, how many pictures the capture gives, and how far they are behind on their way here. A line at most every
//! [EVERY], only for a time in which the pen was used.

use std::time::{Duration, Instant};

/// The time that one line is of.
pub const EVERY: Duration = Duration::from_secs(10);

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
    /// How many were behind one, at most.
    waiting: usize,
}

impl PenDelay {
    /// A sample was given to Windows `took` after it was read, with `waiting` more behind it.
    pub fn sample(&mut self, took: Duration, waiting: usize) {
        self.took.push(took.as_micros().min(u32::MAX.into()) as u32);
        self.waiting = self.waiting.max(waiting);
    }
}

/// The pictures of the captures.
#[derive(Debug)]
pub struct PictureDelay {
    /// When the capture started, and the least time since then that a picture came after its own stamp (the
    /// capture's clock starts at its first picture): the quickest way from the capture to here.
    start: Instant,
    quickest: Option<i64>,
    /// For each picture: when it came less its stamp, in milliseconds.
    came: Vec<i64>,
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
            self.came.push(after);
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
            "pen delay over {:.0} s: {samples} samples, read to Windows median {median:.1} ms, max {max:.1} ms, at \
             most {} waiting; pictures {pictures}, at most {most} in a second",
            over.as_secs_f64(),
            pen.waiting
        );
        if let Some(quickest) = self.quickest.filter(|_| !came.is_empty()) {
            let behind = came
                .into_iter()
                .map(|after| ((after - quickest).max(0) * 1000).min(u32::MAX.into()) as u32)
                .collect();
            let (median, max) = spread(behind);
            line.push_str(&format!(
                ", behind the quickest median {median:.0} ms, max {max:.0} ms"
            ));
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
        pen.sample(Duration::from_micros(200), 0);
        pen.sample(Duration::from_micros(300), 2);
        pen.sample(Duration::from_micros(3_000), 1);
        assert_eq!(
            pictures.line(pen, EVERY).as_deref(),
            Some(
                "pen delay over 10 s: 3 samples, read to Windows median 0.3 ms, max 3.0 ms, at most 2 waiting; \
                 pictures 4, at most 4 in a second, behind the quickest median 10 ms, max 40 ms, sending max 2.0 ms"
            )
        );
    }

    #[test]
    fn nothing_is_said_of_a_time_without_the_pen_and_its_pictures_are_not_counted_later() {
        let start = Instant::now();
        let mut pictures = PictureDelay::new(start);
        pictures.picture(start, None, ms(0));
        assert_eq!(pictures.line(PenDelay::default(), EVERY), None);
        let mut pen = PenDelay::default();
        pen.sample(ms(1), 0);
        assert_eq!(
            pictures.line(pen, EVERY).as_deref(),
            Some(
                "pen delay over 10 s: 1 samples, read to Windows median 1.0 ms, max 1.0 ms, at most 0 waiting; \
                 pictures 0, at most 0 in a second, sending max 0.0 ms"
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
        pen.sample(ms(1), 0);
        let line = pictures.line(pen, ms(2500)).unwrap();
        assert!(
            line.contains("pictures 250, at most 100 in a second"),
            "{line}"
        );
    }
}
