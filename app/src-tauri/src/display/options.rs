//! What the user chooses for the extra screen (the settings file's `display` section). It is read when a use starts.

use crate::apps::store;
use serde::{Deserialize, Serialize};

const SECTION: &str = "display";

/// The size of the picture: the percent of the device's screen.
pub const SCALES: [u32; 3] = [100, 75, 50];

/// Pictures per second, at most.
pub const RATES: [u32; 2] = [60, 30];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    /// The size of the picture: the percent of the device's screen.
    pub scale: u32,
    /// Pictures per second, at most.
    pub fps: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            scale: SCALES[0],
            fps: RATES[0],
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

    pub fn save(self) -> Result<(), String> {
        let value = serde_json::to_value(self.cleaned()).map_err(|e| e.to_string())?;
        store::set_section(SECTION, value)
    }

    /// What is not one of the choices is the first one.
    fn cleaned(self) -> Self {
        let default = Self::default();
        Self {
            scale: if SCALES.contains(&self.scale) {
                self.scale
            } else {
                default.scale
            },
            fps: if RATES.contains(&self.fps) {
                self.fps
            } else {
                default.fps
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_a_choice_becomes_the_first_one() {
        let odd = Options { scale: 33, fps: 7 };
        assert_eq!(odd.cleaned(), Options::default());
        let low = Options { scale: 50, fps: 30 };
        assert_eq!(low.cleaned(), low);
    }

    #[test]
    fn a_file_without_a_key_has_its_default() {
        let read: Options = serde_json::from_str(r#"{"scale": 75}"#).unwrap();
        assert_eq!(read, Options { scale: 75, fps: 60 });
        let none: Options = serde_json::from_str("{}").unwrap();
        assert_eq!(none, Options::default());
    }
}
