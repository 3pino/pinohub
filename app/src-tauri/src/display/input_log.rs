//! What of the device's input reaches this PC, in lines of the log: the first of each kind with where it is, and the
//! counts when the use ends. With the device's own lines (`device: input: …`) and those of what the OS is given, a
//! pen that does nothing shows where it stops.

use super::protocol::{Pen, Touch};

/// By `PenAction`.
const PEN: [&str; 6] = ["down", "move", "up", "cancel", "hover", "leave"];
/// By `TouchAction`.
const TOUCH: [&str; 4] = ["down", "move", "up", "cancel"];

#[derive(Default)]
pub struct Received {
    pen: [u64; PEN.len()],
    touch: [u64; TOUCH.len()],
    /// Something came that the counts written last do not have.
    unwritten: bool,
}

/// A place on the monitor (0..=65535 on each side) as a person reads it.
fn at(x: u16, y: u16) -> String {
    let percent = |value: u16| u32::from(value) * 100 / 65535;
    format!("{}%,{}% of the monitor", percent(x), percent(y))
}

impl Received {
    /// A sample of the pen came; the line when it is the first of its action.
    pub fn pen(&mut self, pen: &Pen) -> Option<String> {
        let action = pen.action as usize;
        self.pen[action] += 1;
        self.unwritten = true;
        (self.pen[action] == 1).then(|| {
            format!(
                "received the first pen {} from the device, at {}, pressure {}%",
                PEN[action],
                at(pen.x, pen.y),
                u32::from(pen.pressure) * 100 / 65535
            )
        })
    }

    /// A finger came; the line when it is the first of its action.
    pub fn touch(&mut self, touch: &Touch) -> Option<String> {
        let action = touch.action as usize;
        self.touch[action] += 1;
        self.unwritten = true;
        (self.touch[action] == 1).then(|| {
            format!(
                "received the first touch {} from the device, at {}",
                TOUCH[action],
                at(touch.x, touch.y)
            )
        })
    }

    /// The counts, when something came that the ones written last do not have.
    pub fn counts(&mut self) -> Option<String> {
        if !std::mem::take(&mut self.unwritten) {
            return None;
        }
        let list = |kind: &str, names: &[&str], counts: &[u64]| {
            let each: Vec<String> = names
                .iter()
                .zip(counts)
                .filter(|(_, count)| **count > 0)
                .map(|(name, count)| format!("{name} {count}"))
                .collect();
            (!each.is_empty()).then(|| format!("{kind} {}", each.join(", ")))
        };
        let both: Vec<String> = [
            list("pen", &PEN, &self.pen),
            list("touch", &TOUCH, &self.touch),
        ]
        .into_iter()
        .flatten()
        .collect();
        Some(format!(
            "received from the device so far: {}",
            both.join("; ")
        ))
    }
}

/// What was not written yet goes when the use ends, however it ends.
impl Drop for Received {
    fn drop(&mut self) {
        if let Some(line) = self.counts() {
            super::log::line(&line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::protocol::{PenAction, TouchAction};
    use super::*;

    fn pen(action: PenAction) -> Pen {
        Pen {
            action,
            eraser: false,
            barrel: false,
            barrel2: false,
            x: 32768,
            y: 65535,
            pressure: 65535 / 2 + 1,
            tilt_x: 0,
            tilt_y: 0,
        }
    }

    #[test]
    fn the_first_of_a_kind_is_a_line_and_the_counts_follow() {
        let mut received = Received::default();
        assert_eq!(received.counts(), None);
        assert_eq!(
            received.pen(&pen(PenAction::Hover)).as_deref(),
            Some(
                "received the first pen hover from the device, at 50%,100% of the monitor, pressure 50%"
            )
        );
        assert_eq!(received.pen(&pen(PenAction::Hover)), None);
        let touch = Touch {
            action: TouchAction::Down,
            pointer: 0,
            x: 0,
            y: 0,
        };
        assert!(received.touch(&touch).is_some());
        assert_eq!(
            received.counts().as_deref(),
            Some("received from the device so far: pen hover 2; touch down 1")
        );
        assert_eq!(received.counts(), None);
        assert!(received.pen(&pen(PenAction::Down)).is_some());
        assert_eq!(
            received.counts().as_deref(),
            Some("received from the device so far: pen down 1, hover 2; touch down 1")
        );
    }
}
