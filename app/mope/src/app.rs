//! Shared state. Every panel message goes through `handle`: the change is applied to a copy, saved,
//! and only then committed and broadcast, so a refused or unsaved change leaves nothing behind.

use crate::config::Config;
use crate::protocol::{
    ClientMsg, PresetOp, Role, Tracking, config_json, error_json, presets_json, state_json,
};
use crate::settings::{self, Settings};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// One outgoing text frame. `panel_only` frames are never sent to overlay sockets.
#[derive(Clone, Debug)]
pub struct Event {
    pub panel_only: bool,
    pub text: Arc<str>,
}

pub struct App {
    settings: Mutex<Settings>,
    path: PathBuf,
    tracking: Mutex<Tracking>,
    events: broadcast::Sender<Event>,
}

impl App {
    pub fn new(settings: Settings, path: PathBuf) -> App {
        let (events, _) = broadcast::channel(64);
        App {
            settings: Mutex::new(settings),
            path,
            tracking: Mutex::new(Tracking::default()),
            events,
        }
    }

    pub fn token(&self) -> String {
        self.settings.lock().expect("settings lock").token.clone()
    }

    pub fn config(&self) -> Config {
        self.settings.lock().expect("settings lock").config.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    /// The frames a socket needs when it connects, or when it has missed events.
    pub fn snapshot(&self, role: Role) -> Vec<String> {
        let s = self.settings.lock().expect("settings lock");
        let tracking = *self.tracking.lock().expect("tracking lock");
        let mut out = vec![config_json(&s.config), state_json(tracking)];
        if role == Role::Panel {
            out.push(presets_json(&s.presets));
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
        match msg {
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
            // Tracking needs mope-input.exe, which this build does not include yet.
            ClientMsg::Track { .. } => Some(error_json("tracking is not available in this build")),
        }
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
            let _ = self.events.send(event);
        }
        None
    }
}

fn no_preset(name: &str) -> String {
    format!("there is no preset called {name}")
}

fn config_event(config: &Config) -> Event {
    Event {
        panel_only: false,
        text: config_json(config).into(),
    }
}

fn presets_event(presets: &BTreeMap<String, Config>) -> Event {
    Event {
        panel_only: true,
        text: presets_json(presets).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Wear;

    fn app_in(name: &str) -> (App, PathBuf) {
        let dir = std::env::temp_dir().join(format!("mope-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(settings::FILE_NAME);
        (App::new(Settings::fresh(), path.clone()), path)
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
        assert!(!ev.panel_only);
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

        // the save emitted a panel-only presets frame
        let _config = rx.try_recv().unwrap();
        let presets = rx.try_recv().unwrap();
        assert!(presets.panel_only);
        assert!(presets.text.contains(r#""names":["day"]"#));

        assert!(
            app.handle(Role::Panel, r#"{"t":"preset","op":"delete","name":"day"}"#)
                .is_none()
        );
        assert!(
            app.handle(Role::Panel, r#"{"t":"preset","op":"load","name":"day"}"#)
                .is_some()
        );

        // presets are on disk, so a restart sees them
        let reopened = settings::open(path.parent().unwrap()).unwrap();
        assert!(reopened.presets.is_empty());
    }

    #[test]
    fn tracking_is_refused_until_the_input_program_exists() {
        let (app, _) = app_in("track");
        let reply = app.handle(Role::Panel, r#"{"t":"track","kb":true,"mouse":false}"#);
        assert!(reply.unwrap().contains("not available"));
        assert!(app.snapshot(Role::Panel)[1].contains(r#""kb":false"#));
    }

    #[test]
    fn panel_snapshot_includes_presets_and_overlay_does_not() {
        let (app, _) = app_in("snapshot");
        assert_eq!(app.snapshot(Role::Overlay).len(), 2);
        assert_eq!(app.snapshot(Role::Panel).len(), 3);
    }
}
