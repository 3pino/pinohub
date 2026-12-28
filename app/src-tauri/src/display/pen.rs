//! The pen of the device as a pen of the PC: what is to be injected for what the device says. Nothing here is of one
//! OS; the injection is (`inject`).
//!
//! What a pen may do is in this order: out of range, near (hover), on the screen (contact), near again, out of range.
//! The frames keep to it whatever the device says, and say it again for a pen that is silent (`keep_alive`): Windows
//! ends one itself after about half a second, on the screen or near it.

use super::protocol::{Pen, PenAction, Touch, TouchAction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PenPhase {
    /// Near the screen (it comes into range with this too).
    Hover,
    Down,
    /// Still on the screen.
    Update,
    /// Lifted, and still near.
    Up,
    /// The contact ended without being one; the pen is out of range after it.
    Cancel,
    /// Out of range.
    Leave,
}

/// What the PC's pen is told. Positions and pressure are 0..=65535, the tilt is in degrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PenFrame {
    pub phase: PenPhase,
    pub x: u16,
    pub y: u16,
    /// 0 unless on the screen.
    pub pressure: u16,
    pub tilt_x: i8,
    pub tilt_y: i8,
    /// The other end of the pen. It does not change while the pen is in range.
    pub eraser: bool,
    pub barrel: bool,
    pub barrel2: bool,
}

/// The pressure of a contact as a part of `full`. A contact presses: 0 would draw nothing.
pub fn contact_pressure(pressure: u16, full: u32) -> u32 {
    ((u64::from(pressure) * u64::from(full) + 32767) / 65535).max(1) as u32
}

impl PenFrame {
    fn of(phase: PenPhase, pen: Pen) -> Self {
        Self {
            phase,
            x: pen.x,
            y: pen.y,
            pressure: match phase {
                PenPhase::Down | PenPhase::Update => pen.pressure,
                _ => 0,
            },
            tilt_x: pen.tilt_x,
            tilt_y: pen.tilt_y,
            eraser: pen.eraser,
            barrel: pen.barrel,
            barrel2: pen.barrel2,
        }
    }

    /// The contact as the finger `pointer`'s, for a pen that Windows does not take (`inject`). A pen that is only
    /// near is nothing to a finger.
    pub fn as_finger(&self, pointer: u8) -> Option<Touch> {
        let action = match self.phase {
            // A finger that is down already is moved by a down (`touch::Fingers`), and one that is not comes down:
            // the pen may be refused in the middle of a contact
            PenPhase::Down | PenPhase::Update => TouchAction::Down,
            PenPhase::Up => TouchAction::Up,
            PenPhase::Cancel => TouchAction::Cancel,
            PenPhase::Hover | PenPhase::Leave => return None,
        };
        Some(Touch {
            action,
            pointer,
            x: self.x,
            y: self.y,
        })
    }

    /// The same place, in another phase that does not press.
    fn then(self, phase: PenPhase) -> Self {
        Self {
            phase,
            pressure: 0,
            ..self
        }
    }
}

/// What the pen did since the PC was given it, for the log: whether the device gives the pressure and the tilt at all.
#[derive(Debug, Default)]
struct Used {
    samples: u64,
    contacts: u64,
    pressure: u16,
    tilt_x: (i8, i8),
    tilt_y: (i8, i8),
    eraser: bool,
    button: bool,
}

#[derive(Default)]
pub struct PenState {
    /// The frame last told, while the pen is in range.
    held: Option<PenFrame>,
    touching: bool,
    used: Used,
}

impl PenState {
    /// The frames for a sample of the pen, in order (none when it says nothing).
    pub fn handle(&mut self, pen: Pen) -> Vec<PenFrame> {
        match pen.action {
            // A move of a pen that is not on the screen: what was lifted by `release` goes on until the next down
            PenAction::Move if !self.touching => Vec::new(),
            PenAction::Down | PenAction::Move => self.near(pen, true),
            PenAction::Hover => self.near(pen, false),
            PenAction::Up => {
                self.note(pen);
                match self.held {
                    Some(held) if self.touching => {
                        // Lifted where it was last told to be
                        let up = held.then(PenPhase::Up);
                        self.held = Some(up);
                        self.touching = false;
                        vec![up]
                    }
                    _ => Vec::new(),
                }
            }
            PenAction::Cancel => self.release(),
            PenAction::Leave => {
                let mut out = Vec::new();
                if let Some(held) = self.held.take() {
                    if self.touching {
                        out.push(held.then(PenPhase::Up));
                    }
                    out.push(held.then(PenPhase::Leave));
                }
                self.touching = false;
                out
            }
        }
    }

    fn near(&mut self, pen: Pen, contact: bool) -> Vec<PenFrame> {
        self.note(pen);
        let mut out = Vec::new();
        if let Some(held) = self.held {
            let turned = held.eraser != pen.eraser;
            if self.touching && (turned || !contact) {
                out.push(held.then(PenPhase::Up));
                self.touching = false;
            }
            // Windows does not take the other end of a pen that has not left
            if turned {
                out.push(held.then(PenPhase::Leave));
                self.held = None;
            }
        }
        let phase = match (contact, self.touching) {
            (false, _) => PenPhase::Hover,
            (true, false) => PenPhase::Down,
            (true, true) => PenPhase::Update,
        };
        if phase == PenPhase::Down {
            self.used.contacts += 1;
        }
        let frame = PenFrame::of(phase, pen);
        self.held = Some(frame);
        self.touching = contact;
        out.push(frame);
        out
    }

    /// The device went away, the monitor changed, or the device took the contact back: the pen leaves.
    pub fn release(&mut self) -> Vec<PenFrame> {
        let Some(held) = self.held.take() else {
            return Vec::new();
        };
        let phase = if std::mem::take(&mut self.touching) {
            PenPhase::Cancel
        } else {
            PenPhase::Leave
        };
        vec![held.then(phase)]
    }

    /// Whether there is a pen to keep alive.
    pub fn in_range(&self) -> bool {
        self.held.is_some()
    }

    /// The frame that tells the pen again as it is.
    pub fn keep_alive(&self) -> Option<PenFrame> {
        self.held.map(|held| PenFrame {
            phase: if self.touching {
                PenPhase::Update
            } else {
                PenPhase::Hover
            },
            ..held
        })
    }

    fn note(&mut self, pen: Pen) {
        let used = &mut self.used;
        used.samples += 1;
        used.pressure = used.pressure.max(pen.pressure);
        used.tilt_x = (used.tilt_x.0.min(pen.tilt_x), used.tilt_x.1.max(pen.tilt_x));
        used.tilt_y = (used.tilt_y.0.min(pen.tilt_y), used.tilt_y.1.max(pen.tilt_y));
        used.eraser |= pen.eraser;
        used.button |= pen.barrel || pen.barrel2;
    }

    /// A line of what the pen did (none when there was no pen).
    pub fn summary(&self) -> Option<String> {
        let used = &self.used;
        (used.samples > 0).then(|| {
            format!(
                "pen: {} samples, {} contacts, pressure up to {}%, tilt x {}..{} y {}..{}, eraser {}, side button {}",
                used.samples,
                used.contacts,
                u32::from(used.pressure) * 100 / 65535,
                used.tilt_x.0,
                used.tilt_x.1,
                used.tilt_y.0,
                used.tilt_y.1,
                used.eraser,
                used.button
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pen(action: PenAction, x: u16, pressure: u16) -> Pen {
        Pen {
            action,
            eraser: false,
            barrel: false,
            barrel2: false,
            x,
            y: 7,
            pressure,
            tilt_x: 30,
            tilt_y: -20,
        }
    }

    fn eraser(action: PenAction, x: u16, pressure: u16) -> Pen {
        Pen {
            eraser: true,
            ..pen(action, x, pressure)
        }
    }

    /// The phases with their places and pressures.
    fn told(frames: Vec<PenFrame>) -> Vec<(PenPhase, u16, u16)> {
        frames.iter().map(|f| (f.phase, f.x, f.pressure)).collect()
    }

    #[test]
    fn a_stroke_is_a_hover_a_down_moves_an_up_and_a_leave() {
        let mut state = PenState::default();
        assert!(!state.in_range());
        assert_eq!(
            told(state.handle(pen(PenAction::Hover, 1, 500))),
            vec![(PenPhase::Hover, 1, 0)]
        );
        assert_eq!(
            told(state.handle(pen(PenAction::Down, 2, 100))),
            vec![(PenPhase::Down, 2, 100)]
        );
        assert_eq!(
            told(state.handle(pen(PenAction::Move, 3, 200))),
            vec![(PenPhase::Update, 3, 200)]
        );
        // Lifted where it was last told to be, and still near
        assert_eq!(
            told(state.handle(pen(PenAction::Up, 9, 0))),
            vec![(PenPhase::Up, 3, 0)]
        );
        assert!(state.in_range());
        assert_eq!(
            told(state.handle(pen(PenAction::Leave, 9, 0))),
            vec![(PenPhase::Leave, 3, 0)]
        );
        assert!(!state.in_range());
        assert!(state.keep_alive().is_none());
    }

    #[test]
    fn a_silent_pen_is_told_again_as_it_is() {
        let mut state = PenState::default();
        state.handle(pen(PenAction::Down, 2, 100));
        let again = state.keep_alive().unwrap();
        assert_eq!(
            (again.phase, again.pressure, again.tilt_x, again.tilt_y),
            (PenPhase::Update, 100, 30, -20)
        );
        state.handle(pen(PenAction::Up, 2, 0));
        assert_eq!(state.keep_alive().unwrap().phase, PenPhase::Hover);
    }

    #[test]
    fn the_other_end_comes_only_after_the_pen_left() {
        let mut state = PenState::default();
        state.handle(pen(PenAction::Hover, 1, 0));
        assert_eq!(
            told(state.handle(eraser(PenAction::Hover, 2, 0))),
            vec![(PenPhase::Leave, 1, 0), (PenPhase::Hover, 2, 0)]
        );
        state.handle(eraser(PenAction::Down, 3, 50));
        // In the middle of a contact too
        assert_eq!(
            told(state.handle(pen(PenAction::Move, 4, 60))),
            vec![
                (PenPhase::Up, 3, 0),
                (PenPhase::Leave, 3, 0),
                (PenPhase::Down, 4, 60)
            ]
        );
    }

    #[test]
    fn what_is_out_of_order_is_put_in_order() {
        let mut state = PenState::default();
        // Nothing is on the screen
        assert!(state.handle(pen(PenAction::Move, 1, 9)).is_empty());
        assert!(state.handle(pen(PenAction::Up, 1, 0)).is_empty());
        assert!(state.handle(pen(PenAction::Cancel, 1, 0)).is_empty());
        assert!(state.handle(pen(PenAction::Leave, 1, 0)).is_empty());
        // A down without a hover, a second down, and a hover without an up
        assert_eq!(
            told(state.handle(pen(PenAction::Down, 2, 10))),
            vec![(PenPhase::Down, 2, 10)]
        );
        assert_eq!(
            told(state.handle(pen(PenAction::Down, 3, 11))),
            vec![(PenPhase::Update, 3, 11)]
        );
        assert_eq!(
            told(state.handle(pen(PenAction::Hover, 4, 0))),
            vec![(PenPhase::Up, 3, 0), (PenPhase::Hover, 4, 0)]
        );
        // It leaves from the screen
        state.handle(pen(PenAction::Down, 5, 12));
        assert_eq!(
            told(state.handle(pen(PenAction::Leave, 5, 0))),
            vec![(PenPhase::Up, 5, 0), (PenPhase::Leave, 5, 0)]
        );
    }

    #[test]
    fn a_cancel_and_a_release_take_the_pen_away() {
        let mut state = PenState::default();
        state.handle(pen(PenAction::Down, 2, 10));
        assert_eq!(
            told(state.handle(pen(PenAction::Cancel, 9, 0))),
            vec![(PenPhase::Cancel, 2, 0)]
        );
        // The stroke goes on on the device: nothing of it is the PC's
        assert!(state.handle(pen(PenAction::Move, 3, 10)).is_empty());
        state.handle(pen(PenAction::Hover, 4, 0));
        assert_eq!(told(state.release()), vec![(PenPhase::Leave, 4, 0)]);
        assert!(state.release().is_empty());
    }

    #[test]
    fn a_pen_that_is_refused_is_a_finger_while_it_touches() {
        let mut state = PenState::default();
        let finger = |frames: Vec<PenFrame>| -> Vec<(TouchAction, u8, u16)> {
            frames
                .iter()
                .filter_map(|f| f.as_finger(9))
                .map(|t| (t.action, t.pointer, t.x))
                .collect()
        };
        // Near: nothing
        assert!(finger(state.handle(pen(PenAction::Hover, 1, 0))).is_empty());
        assert_eq!(
            finger(state.handle(pen(PenAction::Down, 2, 100))),
            vec![(TouchAction::Down, 9, 2)]
        );
        // A move is told as a down too: a finger that is not down yet comes down with it
        assert_eq!(
            finger(state.handle(pen(PenAction::Move, 3, 100))),
            vec![(TouchAction::Down, 9, 3)]
        );
        assert_eq!(
            finger(state.handle(pen(PenAction::Up, 4, 0))),
            vec![(TouchAction::Up, 9, 3)]
        );
        assert!(finger(state.handle(pen(PenAction::Leave, 4, 0))).is_empty());
        state.handle(pen(PenAction::Down, 5, 100));
        assert_eq!(finger(state.release()), vec![(TouchAction::Cancel, 9, 5)]);
    }

    #[test]
    fn a_contact_always_presses() {
        assert_eq!(contact_pressure(0, 1024), 1);
        assert_eq!(contact_pressure(32768, 1024), 512);
        assert_eq!(contact_pressure(65535, 1024), 1024);
        assert_eq!(contact_pressure(65535, 4095), 4095);
    }

    #[test]
    fn the_log_tells_what_the_pen_gave() {
        let mut state = PenState::default();
        assert_eq!(state.summary(), None);
        state.handle(pen(PenAction::Down, 2, 32768));
        state.handle(eraser(PenAction::Hover, 2, 0));
        assert_eq!(
            state.summary().unwrap(),
            "pen: 2 samples, 1 contacts, pressure up to 50%, tilt x 0..30 y -20..0, eraser true, side button false"
        );
    }
}
