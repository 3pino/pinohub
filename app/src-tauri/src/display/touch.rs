//! What a touch on the device does on the PC. The picture is the whole monitor, so a position on it is a position
//! on that monitor.
//!
//! - `Fingers`: the touches as the touches of a touch screen (Windows `InjectTouchInput`): the apps get what a touch
//!   screen gives them (scrolling with one finger, pinching, press and hold as a right click)
//! - `Gestures`: the touches as the mouse, for a PC that cannot inject touch: one finger is the left mouse button (a
//!   tap is a click, a slide is a drag), two fingers sliding up and down scroll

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

/// What a frame of touch input says of one finger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Down,
    /// Still down (a finger that did not move is told too).
    Update,
    Up,
    /// The touch ended without being one (the device took it back, or the monitor changed).
    Cancel,
}

/// A finger in a frame. Positions are 0..=65535 over the monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Contact {
    pub id: u8,
    pub phase: Phase,
    pub x: u16,
    pub y: u16,
}

/// The fingers that are down. Windows wants every finger that is down in every frame, the ones that did not change
/// as updates: a pinch does not work when only the finger that moved is told.
#[derive(Default)]
pub struct Fingers {
    down: BTreeMap<u8, (u16, u16)>,
}

impl Fingers {
    fn frame(&self, special: Option<(u8, Phase)>) -> Vec<Contact> {
        self.down
            .iter()
            .map(|(&id, &(x, y))| Contact {
                id,
                phase: match special {
                    Some((which, phase)) if which == id => phase,
                    _ => Phase::Update,
                },
                x,
                y,
            })
            .collect()
    }

    /// The frame for a touch of the device (none when it says nothing new).
    pub fn handle(&mut self, touch: Touch) -> Vec<Contact> {
        let id = touch.pointer;
        match touch.action {
            TouchAction::Down => {
                // A finger that is down already is told as moved
                let phase = if self.down.contains_key(&id) {
                    Phase::Update
                } else {
                    Phase::Down
                };
                self.down.insert(id, (touch.x, touch.y));
                self.frame(Some((id, phase)))
            }
            TouchAction::Move => {
                if !self.down.contains_key(&id) {
                    return Vec::new();
                }
                self.down.insert(id, (touch.x, touch.y));
                self.frame(None)
            }
            // A finger goes up where it was last told to be: Windows refuses an end somewhere else
            TouchAction::Up => self.end(id, Phase::Up),
            TouchAction::Cancel => self.end(id, Phase::Cancel),
        }
    }

    fn end(&mut self, id: u8, phase: Phase) -> Vec<Contact> {
        if !self.down.contains_key(&id) {
            return Vec::new();
        }
        let frame = self.frame(Some((id, phase)));
        self.down.remove(&id);
        frame
    }

    /// The frame that keeps the fingers that are down alive: Windows ends a touch that is silent for about a second,
    /// and a press and hold is silent (none when no finger is down).
    pub fn keep_alive(&self) -> Vec<Contact> {
        self.frame(None)
    }

    /// The device went away, or the monitor changed, in the middle of a touch: the fingers are lifted.
    pub fn release(&mut self) -> Vec<Contact> {
        let frame: Vec<Contact> = self
            .down
            .iter()
            .map(|(&id, &(x, y))| Contact {
                id,
                phase: Phase::Cancel,
                x,
                y,
            })
            .collect();
        self.down.clear();
        frame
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

    fn contact(id: u8, phase: Phase, x: u16, y: u16) -> Contact {
        Contact { id, phase, x, y }
    }

    #[test]
    fn a_tap_is_a_down_and_an_up_where_the_finger_was() {
        let mut f = Fingers::default();
        assert_eq!(
            f.handle(touch(TouchAction::Down, 0, 100, 200)),
            vec![contact(0, Phase::Down, 100, 200)]
        );
        // The lift is told at the last place the finger was told to be, wherever the device says it was
        assert_eq!(
            f.handle(touch(TouchAction::Up, 0, 150, 250)),
            vec![contact(0, Phase::Up, 100, 200)]
        );
        assert!(f.keep_alive().is_empty());
    }

    #[test]
    fn every_finger_that_is_down_is_in_every_frame() {
        let mut f = Fingers::default();
        f.handle(touch(TouchAction::Down, 0, 10, 10));
        // The second finger comes: the first is told as an update
        assert_eq!(
            f.handle(touch(TouchAction::Down, 1, 20, 20)),
            vec![
                contact(0, Phase::Update, 10, 10),
                contact(1, Phase::Down, 20, 20)
            ]
        );
        // Only the second moves: the first is in the frame all the same
        assert_eq!(
            f.handle(touch(TouchAction::Move, 1, 25, 30)),
            vec![
                contact(0, Phase::Update, 10, 10),
                contact(1, Phase::Update, 25, 30)
            ]
        );
        // The first goes up: the second is told as it is
        assert_eq!(
            f.handle(touch(TouchAction::Up, 0, 10, 10)),
            vec![
                contact(0, Phase::Up, 10, 10),
                contact(1, Phase::Update, 25, 30)
            ]
        );
        assert_eq!(f.keep_alive(), vec![contact(1, Phase::Update, 25, 30)]);
    }

    #[test]
    fn a_cancel_and_a_release_take_the_fingers_back() {
        let mut f = Fingers::default();
        f.handle(touch(TouchAction::Down, 0, 1, 2));
        f.handle(touch(TouchAction::Down, 1, 3, 4));
        assert_eq!(
            f.handle(touch(TouchAction::Cancel, 0, 9, 9)),
            vec![
                contact(0, Phase::Cancel, 1, 2),
                contact(1, Phase::Update, 3, 4)
            ]
        );
        assert_eq!(f.release(), vec![contact(1, Phase::Cancel, 3, 4)]);
        assert!(f.release().is_empty());
        assert!(f.keep_alive().is_empty());
    }

    #[test]
    fn what_a_finger_that_is_not_down_says_is_ignored_and_a_second_down_is_a_move() {
        let mut f = Fingers::default();
        assert!(f.handle(touch(TouchAction::Move, 0, 1, 1)).is_empty());
        assert!(f.handle(touch(TouchAction::Up, 0, 1, 1)).is_empty());
        assert!(f.handle(touch(TouchAction::Cancel, 0, 1, 1)).is_empty());
        f.handle(touch(TouchAction::Down, 0, 1, 1));
        assert_eq!(
            f.handle(touch(TouchAction::Down, 0, 5, 6)),
            vec![contact(0, Phase::Update, 5, 6)]
        );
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
