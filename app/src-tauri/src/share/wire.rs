//! What the two devices say to each other (development/share.md), a line each. The Kotlin side is
//! `ShareServer` and `ShareSession` (plugins/hub/android/src/main/java/dev/pinohub/hub/share).

use serde::{Deserialize, Serialize};

/// Where a target listens, on its `127.0.0.1`: the core hands it the tailnet's connections to this port. It is
/// fixed, because the core's rule which closes it to others is written with it (`ConfigBuilder.kt`), and it is
/// below the ports an OS gives out by itself.
pub const PORT: u16 = 27824;

/// An edge of a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Bottom];

    pub fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
            Side::Top => "top",
            Side::Bottom => "bottom",
        }
    }

    pub fn parse(name: &str) -> Option<Side> {
        Side::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The edge of the other screen which this one leads to.
    pub fn opposite(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
            Side::Top => Side::Bottom,
            Side::Bottom => Side::Top,
        }
    }
}

/// Whether the target can be controlled now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetState {
    Ok,
    /// Its Shizuku is not running (or Pinohub may not use it).
    Shizuku,
    /// Its screen is off.
    Screen,
}

impl TargetState {
    pub fn parse(name: &str) -> Option<TargetState> {
        match name {
            "ok" => Some(TargetState::Ok),
            "shizuku" => Some(TargetState::Shizuku),
            "screen" => Some(TargetState::Screen),
            _ => None,
        }
    }
}

/// A line from the target.
#[derive(Debug, PartialEq)]
pub enum FromTarget {
    State(TargetState),
    /// The cursor left through the edge it came in at.
    Back,
    Pong,
    /// It does not have this device's certificate.
    Unapproved,
    Unknown,
}

pub fn from_target(line: &str) -> FromTarget {
    let mut words = line.split_whitespace();
    match words.next() {
        Some("state") => words
            .next()
            .and_then(TargetState::parse)
            .map_or(FromTarget::Unknown, FromTarget::State),
        Some("back") => FromTarget::Back,
        Some("pong") => FromTarget::Pong,
        Some("unapproved") => FromTarget::Unapproved,
        _ => FromTarget::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_of_the_target_are_read() {
        assert_eq!(
            from_target("state shizuku"),
            FromTarget::State(TargetState::Shizuku)
        );
        assert_eq!(from_target("back"), FromTarget::Back);
        assert_eq!(from_target("pong"), FromTarget::Pong);
        assert_eq!(from_target("unapproved"), FromTarget::Unapproved);
        assert_eq!(from_target("state what"), FromTarget::Unknown);
        assert_eq!(from_target(""), FromTarget::Unknown);
    }

    #[test]
    fn a_side_leads_to_the_opposite_one() {
        for side in Side::ALL {
            assert_eq!(side.opposite().opposite(), side);
            assert_eq!(Side::parse(side.name()), Some(side));
        }
        assert_eq!(Side::Right.opposite(), Side::Left);
        assert_eq!(Side::Top.opposite(), Side::Bottom);
    }
}
