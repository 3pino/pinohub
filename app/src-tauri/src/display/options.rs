//! What the user chooses for the extra screen (the settings file's `display` section). It is read when a use starts.

use crate::data::store;
use serde::{Deserialize, Serialize};

const SECTION: &str = "display";

/// The size of the picture: the percent of the device's screen.
pub const SCALES: [u32; 3] = [100, 75, 50];

/// The Hz of the extra screen, one number for the three: the monitor on the PC, the pictures that are sent (at most
/// this many a second) and the device's screen.
pub const RATES: [u32; 2] = [FAST, PLAIN];
pub const FAST: u32 = 120;
pub const PLAIN: u32 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "Stored")]
pub struct Options {
    /// The size of the picture: the percent of the device's screen.
    pub scale: u32,
    /// The Hz the user chose; none until the user does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hz: Option<u32>,
}

/// The section as a file or a dialog has it.
#[derive(Deserialize)]
struct Stored {
    scale: Option<u32>,
    hz: Option<u32>,
    /// The key before `hz`, of the pictures a second only (60, 30). 60 was written whether or not it was chosen, so
    /// only 30 says what the user wants: the lighter choice.
    fps: Option<u32>,
}

impl From<Stored> for Options {
    fn from(stored: Stored) -> Self {
        Self {
            scale: stored.scale.unwrap_or(SCALES[0]),
            hz: stored.hz.or((stored.fps == Some(30)).then_some(PLAIN)),
        }
    }
}

/// What a dialog shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choices {
    #[serde(flatten)]
    pub options: Options,
    /// The device's screen shows 120 Hz, or it is not known.
    pub fast: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            scale: SCALES[0],
            hz: None,
        }
    }
}

impl Options {
    pub fn read() -> Self {
        store::section(SECTION)
            .and_then(|v| serde_json::from_value::<Options>(v).ok())
            .unwrap_or_default()
            .cleaned()
    }

    /// Keeps what was chosen. A rate that is not given stays as it was.
    pub fn save(self) -> Result<(), String> {
        let kept = Self {
            hz: self.hz.or(Self::read().hz),
            ..self
        };
        let value = serde_json::to_value(kept.cleaned()).map_err(|e| e.to_string())?;
        store::set_section(SECTION, value)
    }

    /// The Hz of a use with a device whose screen shows up to `screen` Hz (none: it did not say). Without a choice
    /// it is 120 where the screen is known to show it.
    pub fn rate(self, screen: Option<u32>) -> u32 {
        match screen {
            Some(screen) if screen >= FAST => self.hz.unwrap_or(FAST),
            Some(_) => PLAIN,
            None => self.hz.unwrap_or(PLAIN),
        }
    }

    /// What is not one of the choices is the nearest one (0 is no choice).
    fn cleaned(self) -> Self {
        let scale = if SCALES.contains(&self.scale) {
            self.scale
        } else {
            Self::default().scale
        };
        let hz = self.hz.filter(|hz| *hz > 0).map(|hz| {
            RATES
                .into_iter()
                .min_by_key(|rate| rate.abs_diff(hz))
                .unwrap_or(PLAIN)
        });
        Self { scale, hz }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(scale: u32, hz: Option<u32>) -> Options {
        Options { scale, hz }
    }

    fn read(json: &str) -> Options {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn what_is_not_a_choice_becomes_one() {
        assert_eq!(options(33, None).cleaned(), Options::default());
        assert_eq!(options(33, Some(0)).cleaned(), Options::default());
        assert_eq!(options(50, Some(30)).cleaned(), options(50, Some(60)));
        assert_eq!(options(50, Some(144)).cleaned(), options(50, Some(120)));
        let chosen = options(75, Some(120));
        assert_eq!(chosen.cleaned(), chosen);
    }

    #[test]
    fn a_file_without_a_key_has_its_default() {
        assert_eq!(read(r#"{"scale": 75}"#), options(75, None));
        assert_eq!(read("{}"), Options::default());
        // No rate is written until one is chosen
        assert_eq!(
            serde_json::to_string(&options(100, None)).unwrap(),
            r#"{"scale":100}"#
        );
    }

    #[test]
    fn the_key_of_before_says_only_that_the_lighter_one_was_wanted() {
        // 60 was in every file
        assert_eq!(read(r#"{"scale": 50, "fps": 60}"#), options(50, None));
        assert_eq!(read(r#"{"scale": 50, "fps": 30}"#), options(50, Some(60)));
        // What was chosen since wins
        assert_eq!(
            read(r#"{"scale": 50, "fps": 30, "hz": 120}"#),
            options(50, Some(120))
        );
        assert_eq!(read(r#"{"scale": 50, "hz": 60}"#), options(50, Some(60)));
    }

    #[test]
    fn the_rate_is_the_chosen_one_as_far_as_the_screen_shows_it() {
        // Not chosen: the fastest the screen shows
        assert_eq!(options(100, None).rate(Some(165)), 120);
        assert_eq!(options(100, None).rate(Some(120)), 120);
        assert_eq!(options(100, None).rate(Some(90)), 60);
        assert_eq!(options(100, None).rate(None), 60);
        assert_eq!(options(100, Some(120)).rate(None), 120);
        // Chosen
        assert_eq!(options(100, Some(60)).rate(Some(165)), 60);
        assert_eq!(options(100, Some(120)).rate(Some(165)), 120);
        // 120 chosen with another device: the nearest this screen shows
        assert_eq!(options(100, Some(120)).rate(Some(60)), 60);
    }
}
