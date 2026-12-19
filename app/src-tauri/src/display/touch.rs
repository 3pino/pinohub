//! What a touch on the device does on the PC: one finger is the left mouse button (a tap is a click, a slide is a
//! drag), two fingers sliding up and down scroll. The picture is the whole monitor, so a position on it is a
//! position on that monitor.

use super::protocol::{Touch, TouchAction};
use std::collections::BTreeMap;

/// What the PC's mouse does. Positions are 0..=65535 over the monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mouse {
    MoveTo(u16, u16),
    LeftDown,
    LeftUp,
    /// 120 is one notch; positive scrolls up.
    Wheel(i32),
}

/// Pixels of a slide that make one notch of the wheel.
const PIXELS_PER_NOTCH: f64 = 40.0;
const NOTCH: f64 = 120.0;

pub struct Gestures {
    /// Height of the monitor in pixels: a slide is turned into notches by it.
    height: f64,
    fingers: BTreeMap<u8, (u16, u16)>,
    /// A finger is down as the left button.
    pressed: bool,
    /// Two fingers have been down since the last time all were up: the rest of the touch is a scroll.
    scrolling: bool,
    /// The wheel's rest that did not make a whole step yet.
    rest: f64,
}

impl Gestures {
    pub fn new(height_px: u32) -> Self {
        Self {
            height: f64::from(height_px.max(1)),
            fingers: BTreeMap::new(),
            pressed: false,
            scrolling: false,
            rest: 0.0,
        }
    }

    /// The monitor turned: its height is another one now.
    pub fn set_height(&mut self, height_px: u32) {
        self.height = f64::from(height_px.max(1));
    }

    pub fn handle(&mut self, touch: Touch) -> Vec<Mouse> {
        let mut out = Vec::new();
        match touch.action {
            TouchAction::Down => {
                let was_alone = self.fingers.is_empty();
                self.fingers.insert(touch.pointer, (touch.x, touch.y));
                if was_alone {
                    self.scrolling = false;
                    self.rest = 0.0;
                    out.push(Mouse::MoveTo(touch.x, touch.y));
                    out.push(Mouse::LeftDown);
                    self.pressed = true;
                } else if self.fingers.len() == 2 && !self.scrolling {
                    // The second finger turns the drag into a scroll: the button comes up where it is
                    self.scrolling = true;
                    self.rest = 0.0;
                    if self.pressed {
                        out.push(Mouse::LeftUp);
                        self.pressed = false;
                    }
                }
            }
            TouchAction::Move => {
                let Some(old) = self.fingers.get(&touch.pointer).copied() else {
                    return out;
                };
                self.fingers.insert(touch.pointer, (touch.x, touch.y));
                if self.scrolling {
                    // The first finger leads: two fingers move alike, and a count of both would scroll twice
                    let leads = self.fingers.keys().next() == Some(&touch.pointer);
                    if leads {
                        let slide = (f64::from(touch.y) - f64::from(old.1)) / 65535.0 * self.height;
                        self.rest += slide / PIXELS_PER_NOTCH * NOTCH;
                        let steps = (self.rest / NOTCH).trunc();
                        if steps != 0.0 {
                            self.rest -= steps * NOTCH;
                            out.push(Mouse::Wheel((steps * NOTCH) as i32));
                        }
                    }
                } else if self.pressed {
                    out.push(Mouse::MoveTo(touch.x, touch.y));
                }
            }
            TouchAction::Up => {
                if self.fingers.remove(&touch.pointer).is_none() {
                    return out;
                }
                if self.pressed {
                    out.push(Mouse::MoveTo(touch.x, touch.y));
                    out.push(Mouse::LeftUp);
                    self.pressed = false;
                }
                if self.fingers.is_empty() {
                    self.scrolling = false;
                }
            }
            TouchAction::Cancel => {
                self.fingers.remove(&touch.pointer);
                if self.pressed {
                    out.push(Mouse::LeftUp);
                    self.pressed = false;
                }
                if self.fingers.is_empty() {
                    self.scrolling = false;
                }
            }
        }
        out
    }

    /// The device went away in the middle of a touch: the button must not stay down.
    pub fn release(&mut self) -> Vec<Mouse> {
        self.fingers.clear();
        self.scrolling = false;
        if self.pressed {
            self.pressed = false;
            vec![Mouse::LeftUp]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(action: TouchAction, pointer: u8, x: u16, y: u16) -> Touch {
        Touch {
            action,
            pointer,
            x,
            y,
        }
    }

    #[test]
    fn a_tap_is_a_click() {
        let mut g = Gestures::new(1000);
        assert_eq!(
            g.handle(touch(TouchAction::Down, 0, 100, 200)),
            vec![Mouse::MoveTo(100, 200), Mouse::LeftDown]
        );
        assert_eq!(
            g.handle(touch(TouchAction::Up, 0, 100, 200)),
            vec![Mouse::MoveTo(100, 200), Mouse::LeftUp]
        );
    }

    #[test]
    fn a_slide_is_a_drag() {
        let mut g = Gestures::new(1000);
        g.handle(touch(TouchAction::Down, 3, 10, 10));
        assert_eq!(
            g.handle(touch(TouchAction::Move, 3, 20, 30)),
            vec![Mouse::MoveTo(20, 30)]
        );
        assert_eq!(
            g.handle(touch(TouchAction::Up, 3, 40, 50)),
            vec![Mouse::MoveTo(40, 50), Mouse::LeftUp]
        );
    }

    #[test]
    fn a_second_finger_ends_the_drag_and_scrolls() {
        // 1000 px high: 40 px (about 2621 units) is one notch
        let mut g = Gestures::new(1000);
        g.handle(touch(TouchAction::Down, 0, 1000, 10000));
        assert_eq!(
            g.handle(touch(TouchAction::Down, 1, 2000, 10000)),
            vec![Mouse::LeftUp]
        );
        // Finger 1 slides alone: only the first finger is counted
        assert!(g
            .handle(touch(TouchAction::Move, 1, 2000, 20000))
            .is_empty());
        let wheel = g.handle(touch(TouchAction::Move, 0, 1000, 12700));
        assert_eq!(wheel, vec![Mouse::Wheel(120)]);
        // Up the screen scrolls down
        let wheel = g.handle(touch(TouchAction::Move, 0, 1000, 9900));
        assert_eq!(wheel, vec![Mouse::Wheel(-120)]);
    }

    #[test]
    fn a_small_slide_adds_up_to_a_notch() {
        let mut g = Gestures::new(1000);
        g.handle(touch(TouchAction::Down, 0, 0, 0));
        g.handle(touch(TouchAction::Down, 1, 0, 0));
        assert!(g.handle(touch(TouchAction::Move, 0, 0, 1000)).is_empty());
        assert!(g.handle(touch(TouchAction::Move, 0, 0, 2000)).is_empty());
        assert_eq!(
            g.handle(touch(TouchAction::Move, 0, 0, 3000)),
            vec![Mouse::Wheel(120)]
        );
    }

    #[test]
    fn the_height_of_a_monitor_that_turned_sets_the_notch() {
        let mut g = Gestures::new(1000);
        // 2000 px high: a notch is 40 px, which is half as many units
        g.set_height(2000);
        g.handle(touch(TouchAction::Down, 0, 0, 0));
        g.handle(touch(TouchAction::Down, 1, 0, 0));
        assert!(g.handle(touch(TouchAction::Move, 0, 0, 1000)).is_empty());
        assert_eq!(
            g.handle(touch(TouchAction::Move, 0, 0, 1311)),
            vec![Mouse::Wheel(120)]
        );
        g.set_height(0);
        assert!(g.release().is_empty());
    }

    #[test]
    fn lifting_the_fingers_of_a_scroll_clicks_nothing_and_a_new_touch_starts_over() {
        let mut g = Gestures::new(1000);
        g.handle(touch(TouchAction::Down, 0, 0, 0));
        g.handle(touch(TouchAction::Down, 1, 0, 0));
        assert!(g.handle(touch(TouchAction::Up, 0, 0, 0)).is_empty());
        assert!(g.handle(touch(TouchAction::Up, 1, 0, 0)).is_empty());
        assert_eq!(
            g.handle(touch(TouchAction::Down, 0, 5, 6)),
            vec![Mouse::MoveTo(5, 6), Mouse::LeftDown]
        );
    }

    #[test]
    fn a_cancel_and_a_release_let_the_button_go() {
        let mut g = Gestures::new(1000);
        g.handle(touch(TouchAction::Down, 0, 1, 1));
        assert_eq!(
            g.handle(touch(TouchAction::Cancel, 0, 1, 1)),
            vec![Mouse::LeftUp]
        );
        g.handle(touch(TouchAction::Down, 0, 1, 1));
        assert_eq!(g.release(), vec![Mouse::LeftUp]);
        assert!(g.release().is_empty());
    }

    #[test]
    fn a_move_of_a_finger_that_is_not_down_is_ignored() {
        let mut g = Gestures::new(1000);
        assert!(g.handle(touch(TouchAction::Move, 0, 1, 1)).is_empty());
        assert!(g.handle(touch(TouchAction::Up, 0, 1, 1)).is_empty());
    }
}
