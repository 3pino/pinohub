//! The touches and the pen of the device, as the input of the PC: the touches through KWin as a touch screen's
//! (`org_kde_kwin_fake_input`), the pen as a pen tablet's (`tablet`), both on the virtual monitor.
//!
//! The pen is a pen only with the user's permission; the tablet is made when the use starts with it, or when it is
//! given while the use goes (the use then tells the device to send the pen as one).

use super::super::delay::PenDelay;
use super::super::pen::{PenFrame, PenPhase, PenState};
use super::super::protocol::{Pen, Touch};
use super::super::touch::{Contact, Fingers, Phase};
use super::kwin::Kwin;
use super::tablet::{self, Tablet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

/// How often it is looked whether the pen is allowed now.
const LOOK: Duration = Duration::from_secs(1);

/// Failures of the pen that are written down (the rest are the same).
const FAILURES_LOGGED: u32 = 5;

pub struct Input {
    kwin: Arc<Kwin>,
    fingers: Mutex<Fingers>,
    pen: Mutex<Stylus>,
    /// The tablet is there, on the monitor.
    ready: AtomicBool,
}

#[derive(Default)]
struct Stylus {
    state: PenState,
    tablet: Option<Tablet>,
    failures: u32,
    /// Frames the tablet took, and whether one of them was a contact.
    written: u64,
    contacted: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where a place on the monitor (0..=65535 on each side) is on the desktop.
fn on_desktop(x: u16, y: u16, monitor: (f64, f64, f64, f64)) -> (f64, f64) {
    let across = |value: u16, from: f64, size: f64| {
        from + f64::from(value) / 65535.0 * (size - 1.0).max(0.0)
    };
    (
        across(x, monitor.0, monitor.2),
        across(y, monitor.1, monitor.3),
    )
}

impl Input {
    /// The input of the monitor that `kwin` has. Blocks while the pen tablet is made.
    pub fn new(kwin: Arc<Kwin>) -> Arc<Self> {
        let input = Arc::new(Self {
            kwin,
            fingers: Mutex::default(),
            pen: Mutex::default(),
            ready: AtomicBool::new(false),
        });
        input.make_tablet();
        watch(Arc::downgrade(&input));
        input
    }

    /// Makes the tablet when the user allows it and it is not there yet.
    fn make_tablet(&self) {
        if self.ready.load(Ordering::SeqCst) || !tablet::allowed() {
            return;
        }
        let Some(output) = self.kwin.output() else {
            return;
        };
        let made = Tablet::new().and_then(|mut tablet| {
            tablet.put_on(&output)?;
            tablet.greet().map_err(|e| e.to_string())?;
            Ok(tablet)
        });
        let mut pen = lock(&self.pen);
        match made {
            Ok(tablet) => {
                crate::display::log::line("the pen is a pen tablet on the monitor");
                tablet::log_kwin(tablet.sysname());
                pen.tablet = Some(tablet);
                self.ready.store(true, Ordering::SeqCst);
            }
            Err(why) => {
                pen.failed(&format!("the pen tablet cannot be made: {why}"));
            }
        }
    }

    pub fn touch(&self, touch: Touch) {
        let mut fingers = lock(&self.fingers);
        let frame = fingers.handle(touch);
        self.tell(&frame);
    }

    /// The fingers to KWin, which takes a change of one as it comes.
    fn tell(&self, frame: &[Contact]) {
        if frame.is_empty() {
            return;
        }
        let Some(monitor) = self.kwin.geometry() else {
            return;
        };
        // KWin takes back every touch at once
        if frame.iter().any(|c| c.phase == Phase::Cancel) {
            self.kwin.touch_cancel();
            self.kwin.touch_frame();
            return;
        }
        for contact in frame {
            let id = u32::from(contact.id);
            let (x, y) = on_desktop(contact.x, contact.y, monitor);
            match contact.phase {
                Phase::Down => self.kwin.touch_down(id, x, y),
                Phase::Update => self.kwin.touch_motion(id, x, y),
                Phase::Up | Phase::Cancel => self.kwin.touch_up(id),
            }
        }
        self.kwin.touch_frame();
    }

    /// Whether the pen is a pen on this PC (else the device is to send it as a finger).
    pub fn takes_pen(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }

    /// The log's times of the pen are taken on Windows only (`delay`).
    pub fn pen_delay(&self) -> PenDelay {
        PenDelay::default()
    }

    pub fn pen(&self, pen: Pen) {
        let mut stylus = lock(&self.pen);
        let frames = stylus.state.handle(pen);
        stylus.tell(&frames);
    }

    /// The monitor is another one now (the device turned): the pen is put on it. The touches look for it each time.
    pub fn follow(&self) {
        let mut stylus = lock(&self.pen);
        let frames = stylus.state.release();
        stylus.tell(&frames);
        if let (Some(tablet), Some(output)) = (&stylus.tablet, self.kwin.output()) {
            if let Err(why) = tablet.put_on(&output) {
                stylus.failed(&format!(
                    "the pen tablet cannot be put on the monitor: {why}"
                ));
            }
        }
    }

    /// The device went away in the middle of a touch: the fingers and the pen must not stay down.
    pub fn release(&self) {
        let mut fingers = lock(&self.fingers);
        let frame = fingers.release();
        self.tell(&frame);
        let mut stylus = lock(&self.pen);
        let frames = stylus.state.release();
        stylus.tell(&frames);
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.release();
        let stylus = lock(&self.pen);
        if let Some(line) = stylus.state.summary() {
            crate::display::log::line(&line);
            crate::display::log::line(&format!(
                "pen: {} frames written to the pen tablet, {} failures",
                stylus.written, stylus.failures
            ));
        }
    }
}

impl Stylus {
    fn tell(&mut self, frames: &[PenFrame]) {
        for frame in frames {
            let Some(tablet) = &mut self.tablet else {
                return;
            };
            if let Err(why) = tablet.tell(frame) {
                self.failed(&format!("the pen could not be injected: {why}"));
                return;
            }
            self.written += 1;
            if frame.phase == PenPhase::Down && !self.contacted {
                self.contacted = true;
                crate::display::log::line(&format!(
                    "the first pen contact was written to the pen tablet, at {}%,{}% of the monitor",
                    u32::from(frame.x) * 100 / 65535,
                    u32::from(frame.y) * 100 / 65535
                ));
                // Where KWin has the tablet now that the pen is used
                tablet::log_kwin(tablet.sysname());
            }
        }
    }

    fn failed(&mut self, line: &str) {
        self.failures += 1;
        if self.failures <= FAILURES_LOGGED {
            crate::display::log::line(line);
        }
    }
}

/// Makes the tablet when the user allows the pen while the use goes; ends with the input.
fn watch(input: Weak<Input>) {
    let _ = std::thread::Builder::new()
        .name("pinohub-pen".into())
        .spawn(move || loop {
            std::thread::sleep(LOOK);
            let Some(input) = input.upgrade() else {
                return;
            };
            input.make_tablet();
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_on_the_monitor_is_a_place_of_the_desktop() {
        // A monitor of 1280x800 right of another: its corners are its first and last pixels
        let monitor = (1920.0, 0.0, 1280.0, 800.0);
        assert_eq!(on_desktop(0, 0, monitor), (1920.0, 0.0));
        assert_eq!(on_desktop(65535, 65535, monitor), (3199.0, 799.0));
    }
}
