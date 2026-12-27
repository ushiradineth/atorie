//! The character's settings. Shape and ranges: `.agents/plans/mope-v1.md` ("Config").

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Props the overlay can show or hide, as used by `show` in the config.
pub const SHOW_KEYS: [&str; 6] = ["cat", "coffee", "lamp", "table", "mouse", "kb"];

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Wear {
    Shu,
    None,
    Hoodie,
    Beanie,
    Nightcap,
    Headset,
    Aviator,
    Catcap,
    Lantern,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mood {
    Auto,
    Sad,
    Hype,
    Sleep,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Scene {
    Over,
    Shop,
    Room,
    Clean,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Ambient {
    Rest,
    Pretend,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub wear: Wear,
    pub mood: Mood,
    pub scene: Scene,
    pub slant: f64,
    pub show: BTreeMap<String, u8>,
    pub ambient: Ambient,
    pub sleep_after: u16,
    pub sensitivity: f64,
    pub colors: BTreeMap<String, String>,
}

/// A panel change. Every field is optional; `None` leaves the setting alone.
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Patch {
    pub wear: Option<Wear>,
    pub mood: Option<Mood>,
    pub scene: Option<Scene>,
    pub slant: Option<f64>,
    pub show: Option<BTreeMap<String, u8>>,
    pub ambient: Option<Ambient>,
    pub sleep_after: Option<u16>,
    pub sensitivity: Option<f64>,
    /// `null` removes that colour override.
    pub colors: Option<BTreeMap<String, Option<String>>>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            wear: Wear::Shu,
            mood: Mood::Auto,
            scene: Scene::Over,
            slant: 11.0,
            show: [
                ("cat", 1),
                ("coffee", 0),
                ("lamp", 0),
                ("table", 0),
                ("mouse", 1),
                ("kb", 1),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
            ambient: Ambient::Rest,
            sleep_after: 0,
            sensitivity: 1.0,
            colors: BTreeMap::new(),
        }
    }
}

impl Config {
    /// Applies a patch to a copy of this config. Nothing changes unless the whole result is valid.
    pub fn with_patch(&self, patch: Patch) -> Result<Config, String> {
        let mut next = self.clone();
        if let Some(v) = patch.wear {
            next.wear = v;
        }
        if let Some(v) = patch.mood {
            next.mood = v;
        }
        if let Some(v) = patch.scene {
            next.scene = v;
        }
        if let Some(v) = patch.slant {
            next.slant = v;
        }
        if let Some(show) = patch.show {
            next.show.extend(show);
        }
        if let Some(v) = patch.ambient {
            next.ambient = v;
        }
        if let Some(v) = patch.sleep_after {
            next.sleep_after = v;
        }
        if let Some(v) = patch.sensitivity {
            next.sensitivity = v;
        }
        if let Some(colors) = patch.colors {
            for (key, value) in colors {
                match value {
                    Some(hex) => {
                        next.colors.insert(key, hex.to_ascii_lowercase());
                    }
                    None => {
                        next.colors.remove(&key);
                    }
                }
            }
        }
        next.validate()?;
        Ok(next)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(-25.0..=25.0).contains(&self.slant) {
            return Err("slant must be between -25 and 25".into());
        }
        if self.sleep_after > 600 {
            return Err("sleep timer must be between 0 and 600 seconds".into());
        }
        if !(0.1..=5.0).contains(&self.sensitivity) {
            return Err("sensitivity must be between 0.1 and 5".into());
        }
        for (key, value) in &self.show {
            if !SHOW_KEYS.contains(&key.as_str()) {
                return Err(format!("unknown prop {key}"));
            }
            if *value > 1 {
                return Err(format!("prop {key} must be 0 or 1"));
            }
        }
        for (key, value) in &self.colors {
            if !valid_color_key(key) {
                return Err(format!("invalid colour key {key}"));
            }
            if !valid_hex(value) {
                return Err(format!("colour {key} must be #rrggbb"));
            }
        }
        Ok(())
    }
}

/// Keys are 1 to 32 letters or dots, such as `skin` or `shu.main`.
fn valid_color_key(key: &str) -> bool {
    (1..=32).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphabetic() || b == b'.')
}

fn valid_hex(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(json: &str) -> Patch {
        serde_json::from_str(json).expect("test patch parses")
    }

    #[test]
    fn defaults_match_the_approved_look() {
        let c = Config::default();
        assert_eq!(c.wear, Wear::Shu);
        assert_eq!(c.scene, Scene::Over);
        assert_eq!(c.slant, 11.0);
        assert_eq!(c.show["mouse"], 1);
        assert_eq!(c.show["coffee"], 0);
        assert!(c.colors.is_empty());
        c.validate().unwrap();
    }

    #[test]
    fn valid_patch_merges_show_and_colours() {
        let base = Config::default();
        let next = base
            .with_patch(patch(r##"{"show":{"cat":0},"colors":{"skin":"#ABCDEF"}}"##))
            .unwrap();
        assert_eq!(next.show["cat"], 0);
        assert_eq!(next.show["kb"], 1);
        assert_eq!(next.colors["skin"], "#abcdef");
    }

    #[test]
    fn null_colour_removes_the_override() {
        let base = Config::default()
            .with_patch(patch(r##"{"colors":{"skin":"#00ff00"}}"##))
            .unwrap();
        let next = base
            .with_patch(patch(r##"{"colors":{"skin":null}}"##))
            .unwrap();
        assert!(next.colors.is_empty());
    }

    #[test]
    fn invalid_values_are_rejected() {
        let base = Config::default();
        for bad in [
            r##"{"slant":26}"##,
            r##"{"slant":-25.5}"##,
            r##"{"sleepAfter":601}"##,
            r##"{"sensitivity":0.05}"##,
            r##"{"sensitivity":6}"##,
            r##"{"show":{"keyboard":1}}"##,
            r##"{"show":{"cat":2}}"##,
            r##"{"colors":{"skin":"green"}}"##,
            r##"{"colors":{"skin":"#12345"}}"##,
            r##"{"colors":{"bad key":"#123456"}}"##,
            r##"{"colors":{"":"#123456"}}"##,
            r##"{"mood":"angry"}"##,
            r##"{"wear":"crown"}"##,
            r##"{"sleepAfter":-1}"##,
            r##"{"unknown":1}"##,
        ] {
            assert!(
                serde_json::from_str::<Patch>(bad)
                    .map_err(|e| e.to_string())
                    .and_then(|p| base.with_patch(p))
                    .is_err(),
                "should be refused: {bad}"
            );
        }
    }

    #[test]
    fn a_bad_field_rejects_the_whole_patch() {
        let base = Config::default();
        let result = base.with_patch(patch(r##"{"wear":"hoodie","slant":99}"##));
        assert!(result.is_err());
    }

    #[test]
    fn wire_names_match_the_protocol() {
        let json = serde_json::to_value(Config::default()).unwrap();
        assert_eq!(json["sleepAfter"], 0);
        assert_eq!(json["ambient"], "rest");
        assert_eq!(json["scene"], "over");
        assert_eq!(json["wear"], "shu");
    }
}
