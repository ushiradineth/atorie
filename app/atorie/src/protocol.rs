//! Wire messages. Shapes: `docs/SPEC.md` and `docs/plans/atorie-v1.md` ("Other messages").

use crate::config::{Config, Patch};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The overlay page (OBS Browser Source). Read only.
    Overlay,
    /// The settings panel. May change settings.
    Panel,
}

#[derive(Deserialize, Debug)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
pub enum ClientMsg {
    Voice { on: bool },
    Mics,
    Mic { id: String },
    Calibrate { op: CalibrateOp },
    Set { patch: Patch },
    Track { kb: bool, mouse: bool },
    Preset { op: PresetOp, name: String },
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PresetOp {
    Save,
    Load,
    Delete,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum CalibrateOp {
    Start,
    Cancel,
    Reset,
}

/// Live tracking switches. Never saved; both are off at every launch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tracking {
    pub kb: bool,
    pub mouse: bool,
}

#[derive(Serialize)]
struct ConfigMsg<'a> {
    t: &'static str,
    #[serde(flatten)]
    config: &'a Config,
}

#[derive(Serialize)]
struct StateMsg {
    t: &'static str,
    kb: bool,
    mouse: bool,
    voice: bool,
}

#[derive(Serialize)]
struct PresetsMsg<'a> {
    t: &'static str,
    names: Vec<&'a str>,
}

#[derive(Serialize)]
struct ErrorMsg<'a> {
    t: &'static str,
    message: &'a str,
}

pub fn config_json(config: &Config) -> String {
    serde_json::to_string(&ConfigMsg {
        t: "config",
        config,
    })
    .expect("config serialises")
}

pub fn state_json(tracking: Tracking, voice: bool) -> String {
    serde_json::to_string(&StateMsg {
        t: "state",
        kb: tracking.kb,
        mouse: tracking.mouse,
        voice,
    })
    .expect("state serialises")
}

pub fn presets_json(presets: &BTreeMap<String, Config>) -> String {
    let names = presets.keys().map(String::as_str).collect();
    serde_json::to_string(&PresetsMsg {
        t: "presets",
        names,
    })
    .expect("presets serialise")
}

pub fn error_json(message: &str) -> String {
    serde_json::to_string(&ErrorMsg {
        t: "error",
        message,
    })
    .expect("error serialises")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_message_is_flat_with_the_type_tag() {
        let json: serde_json::Value =
            serde_json::from_str(&config_json(&Config::default())).unwrap();
        assert_eq!(json["t"], "config");
        assert_eq!(json["sensitivity"], 1.0);
        assert_eq!(json["show"]["kb"], 1);
    }

    #[test]
    fn client_messages_parse() {
        let set: ClientMsg = serde_json::from_str(r#"{"t":"set","patch":{"slant":3}}"#).unwrap();
        assert!(matches!(set, ClientMsg::Set { .. }));
        let track: ClientMsg =
            serde_json::from_str(r#"{"t":"track","kb":true,"mouse":false}"#).unwrap();
        assert!(matches!(
            track,
            ClientMsg::Track {
                kb: true,
                mouse: false
            }
        ));
        let preset: ClientMsg =
            serde_json::from_str(r#"{"t":"preset","op":"load","name":"a"}"#).unwrap();
        assert!(matches!(
            preset,
            ClientMsg::Preset {
                op: PresetOp::Load,
                ..
            }
        ));
        assert!(serde_json::from_str::<ClientMsg>(r#"{"t":"fly"}"#).is_err());
    }

    #[test]
    fn presets_list_names_only() {
        let mut presets = BTreeMap::new();
        presets.insert("b".to_string(), Config::default());
        presets.insert("a".to_string(), Config::default());
        assert_eq!(
            presets_json(&presets),
            r#"{"t":"presets","names":["a","b"]}"#
        );
    }
}
