//! Shared state. Every panel message goes through `handle`: a settings change is applied to a copy,
//! saved, and only then committed and broadcast, so a refused or unsaved change leaves nothing behind.

use crate::config::Config;
use crate::protocol::{
    CalibrateOp, ClientMsg, PresetOp, Role, config_json, error_json, presets_json, state_json,
};
use crate::settings::{self, Settings};
use crate::tracking::Live;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// Who may receive a frame. Keystroke-derived frames are overlay only: the panel never sees them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    Everyone,
    PanelOnly,
    OverlayOnly,
}

impl Audience {
    pub fn reaches(self, role: Role) -> bool {
        match self {
            Audience::Everyone => true,
            Audience::PanelOnly => role == Role::Panel,
            Audience::OverlayOnly => role == Role::Overlay,
        }
    }
}

/// One outgoing text frame.
#[derive(Clone, Debug)]
pub struct Event {
    pub audience: Audience,
    pub text: Arc<str>,
}

pub struct App {
    pub(crate) settings: Arc<Mutex<Settings>>,
    pub voice: crate::voice::Voice,
    pub port: u16,
    path: PathBuf,
    pub live: Arc<Live>,
}

impl App {
    /// `program` is the `atorie-input` binary that tracking runs.
    pub fn new(settings: Settings, path: PathBuf, program: PathBuf) -> App {
        let (events, _) = broadcast::channel(256);
        let voice_program = program.with_file_name(if cfg!(windows) {
            "atorie-voice.exe"
        } else {
            "atorie-voice"
        });
        let settings = Arc::new(Mutex::new(settings));
        let live = Arc::new(Live::new(program, events));
        App {
            voice: crate::voice::Voice::new(
                voice_program,
                live.clone(),
                settings.clone(),
                path.clone(),
            ),
            port: crate::server::PORT,
            settings,
            path,
            live,
        }
    }

    pub fn token(&self) -> String {
        self.settings.lock().expect("settings lock").token.clone()
    }

    pub fn config(&self) -> Config {
        self.settings.lock().expect("settings lock").config.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.live.events.subscribe()
    }

    /// The frames a socket needs when it connects, or when it has missed events.
    pub fn snapshot(&self, role: Role) -> Vec<String> {
        let s = self.settings.lock().expect("settings lock");
        let tracking = self.live.tracking.lock().expect("tracking lock");
        let voice = self.live.voice.lock().expect("voice lock");
        let mut out = vec![config_json(&s.config), state_json(*tracking, voice.on)];
        if voice.on {
            out.push(voice.mood.to_string());
            out.push(voice.laugh.to_string());
        }
        if role == Role::Panel {
            out.push(presets_json(&s.presets));
            if voice.on
                && let Some(ready) = &voice.ready
            {
                out.push(ready.to_string());
            }
            out.push(voice.fault.to_string());
            out.push(crate::voice::mics(&voice, &s.mic).to_string());
            out.push(crate::voice::profile_saved(&s).to_string());
        }
        out
    }

    /// Handles one text frame. Returns an error frame for the sender, if there is one.
    /// Overlay sockets are read-only, so their messages are dropped without a reply.
    pub fn handle(&self, role: Role, text: &str) -> Option<String> {
        if role != Role::Panel {
            return None;
        }
        let msg: ClientMsg = match serde_json::from_str(text) {
            Ok(msg) => msg,
            Err(_) => return Some(error_json("unrecognised message")),
        };
        let retune = matches!(
            &msg,
            ClientMsg::Set { .. }
                | ClientMsg::Preset {
                    op: PresetOp::Load,
                    ..
                }
        );
        let reply = match msg {
            ClientMsg::Voice { on } => self.voice.set(on).err().map(|m| error_json(&m)),
            ClientMsg::Mics => self.voice.list().err().map(|m| error_json(&m)),
            ClientMsg::Mic { id } => {
                if !crate::voice::valid_mic(&id) {
                    return Some(error_json("invalid microphone id"));
                }
                if self.settings.lock().expect("settings lock").mic == id {
                    return None;
                }
                self.voice.restart_after(|| {
                    self.commit(|s| {
                        s.mic = id;
                        let state = self.live.voice.lock().expect("voice lock");
                        Ok(vec![Event {
                            audience: Audience::PanelOnly,
                            text: crate::voice::mics(&state, &s.mic).to_string().into(),
                        }])
                    })
                })
            }
            ClientMsg::Calibrate {
                op: CalibrateOp::Reset,
            } => self.voice.restart_after(|| {
                self.commit(|s| {
                    s.profile = None;
                    Ok(vec![Event {
                        audience: Audience::PanelOnly,
                        text: crate::voice::profile_saved(s).to_string().into(),
                    }])
                })
            }),
            ClientMsg::Calibrate { op } => self
                .voice
                .calibrate(match op {
                    CalibrateOp::Start => "start",
                    CalibrateOp::Cancel => "cancel",
                    CalibrateOp::Reset => unreachable!(),
                })
                .err()
                .map(|m| error_json(&m)),
            ClientMsg::Set { patch } => self.commit(|s| {
                s.config = s.config.with_patch(patch)?;
                Ok(vec![config_event(&s.config)])
            }),
            ClientMsg::Preset { op, name } => self.commit(|s| match op {
                PresetOp::Save => {
                    settings::check_preset_name(&name)?;
                    s.presets.insert(name, s.config.clone());
                    Ok(vec![presets_event(&s.presets)])
                }
                PresetOp::Load => {
                    s.config = s
                        .presets
                        .get(&name)
                        .cloned()
                        .ok_or_else(|| no_preset(&name))?;
                    Ok(vec![config_event(&s.config)])
                }
                PresetOp::Delete => {
                    if s.presets.remove(&name).is_none() {
                        return Err(no_preset(&name));
                    }
                    Ok(vec![presets_event(&s.presets)])
                }
            }),
            // Tracking is not saved: the switches are off again after every restart.
            ClientMsg::Track { kb, mouse } => self
                .live
                .set_switches(kb, mouse)
                .err()
                .map(|m| error_json(&m)),
        };
        if reply.is_none() && retune {
            return self.voice.retune().err().map(|m| error_json(&m));
        }
        reply
    }

    fn commit(
        &self,
        change: impl FnOnce(&mut Settings) -> Result<Vec<Event>, String>,
    ) -> Option<String> {
        let mut guard = self.settings.lock().expect("settings lock");
        let mut next = guard.clone();
        let events = match change(&mut next) {
            Ok(events) => events,
            Err(message) => return Some(error_json(&message)),
        };
        if let Err(e) = next.save(&self.path) {
            return Some(error_json(&format!("could not save settings: {e}")));
        }
        *guard = next;
        for event in events {
            // no receivers just means no sockets are open
            let _ = self.live.events.send(event);
        }
        None
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.voice.set(false);
        let _ = self.live.set_switches(false, false);
    }
}

fn no_preset(name: &str) -> String {
    format!("there is no preset called {name}")
}

fn config_event(config: &Config) -> Event {
    Event {
        audience: Audience::Everyone,
        text: config_json(config).into(),
    }
}

fn presets_event(presets: &BTreeMap<String, Config>) -> Event {
    Event {
        audience: Audience::PanelOnly,
        text: presets_json(presets).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Wear;

    fn app_in(name: &str) -> (App, PathBuf) {
        let dir = std::env::temp_dir().join(format!("atorie-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(settings::FILE_NAME);
        (
            App::new(
                Settings::fresh(),
                path.clone(),
                PathBuf::from("/nonexistent/atorie-input"),
            ),
            path,
        )
    }

    #[test]
    fn overlay_sockets_cannot_change_anything() {
        let (app, path) = app_in("readonly");
        let before = app.config();
        let reply = app.handle(Role::Overlay, r#"{"t":"set","patch":{"wear":"hoodie"}}"#);
        assert!(reply.is_none());
        assert_eq!(app.config(), before);
        assert!(!path.exists());
    }

    #[test]
    fn invalid_patch_changes_nothing_and_is_not_saved() {
        let (app, path) = app_in("invalid");
        let before = app.config();
        let reply = app.handle(
            Role::Panel,
            r#"{"t":"set","patch":{"wear":"hoodie","slant":99}}"#,
        );
        assert!(reply.unwrap().contains("slant"));
        assert_eq!(app.config(), before);
        assert!(!path.exists());
    }

    #[test]
    fn valid_patch_commits_and_broadcasts_to_everyone() {
        let (app, _) = app_in("broadcast");
        let mut rx = app.subscribe();
        assert!(
            app.handle(Role::Panel, r#"{"t":"set","patch":{"wear":"hoodie"}}"#)
                .is_none()
        );
        assert_eq!(app.config().wear, Wear::Hoodie);
        let ev = rx.try_recv().unwrap();
        assert_eq!(ev.audience, Audience::Everyone);
        assert!(ev.text.contains(r#""wear":"hoodie""#));
    }

    #[test]
    fn presets_save_load_and_delete() {
        let (app, path) = app_in("presets");
        let mut rx = app.subscribe();
        app.handle(Role::Panel, r#"{"t":"set","patch":{"wear":"beanie"}}"#);
        assert!(
            app.handle(Role::Panel, r#"{"t":"preset","op":"save","name":"day"}"#)
                .is_none()
        );
        app.handle(Role::Panel, r#"{"t":"set","patch":{"wear":"aviator"}}"#);
        assert!(
            app.handle(Role::Panel, r#"{"t":"preset","op":"load","name":"day"}"#)
                .is_none()
        );
        assert_eq!(app.config().wear, Wear::Beanie);

        // the first config frame is from the set, then the save's presets frame
        let _config = rx.try_recv().unwrap();
        let presets = rx.try_recv().unwrap();
        assert_eq!(presets.audience, Audience::PanelOnly);
        assert!(presets.text.contains(r#""names":["day"]"#));

        assert!(
            app.handle(Role::Panel, r#"{"t":"preset","op":"delete","name":"day"}"#)
                .is_none()
        );
        assert!(
            app.handle(Role::Panel, r#"{"t":"preset","op":"load","name":"day"}"#)
                .is_some()
        );

        let reopened = settings::open(path.parent().unwrap()).unwrap();
        assert!(reopened.presets.is_empty());
    }

    #[test]
    fn panel_snapshot_includes_presets_and_overlay_does_not() {
        let (app, _) = app_in("snapshot");
        assert_eq!(app.snapshot(Role::Overlay).len(), 2);
        assert_eq!(app.snapshot(Role::Panel).len(), 6);
    }
}
