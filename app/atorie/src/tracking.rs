//! Independent input and voice lifecycles on the shared child transport.
use crate::app::{Audience, Event};
use crate::child::{Runner, lock};
use crate::protocol::{Tracking, state_json};
use crate::voice::VoiceState;
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

const MAX_LINE: usize = 256;
const MAX_BLOCK_ID: u8 = 10;
const MAX_MOVE: i32 = 10_000;
/// The child's lines. Anything else is dropped.
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
enum ChildLine {
    Block { id: u8, down: bool },
    Move { dx: i32, dy: i32 },
    Click { down: bool },
    Release,
    Stop,
    // only when the stop shortcut could not be registered; shown in the panel
    Hotkey { ok: bool },
}

/// A checked line, ready to send.
pub struct Forward {
    pub audience: Audience,
    pub json: String,
}

/// Checks one line and returns what to forward, or `None` to drop it.
/// The text is never logged, so nothing about what was typed leaves this function.
pub fn checked(line: &str) -> Option<Forward> {
    if line.len() > MAX_LINE {
        return None;
    }
    let msg: ChildLine = serde_json::from_str(line).ok()?;
    let overlay = |value: serde_json::Value| {
        Some(Forward {
            audience: Audience::OverlayOnly,
            json: value.to_string(),
        })
    };
    match msg {
        ChildLine::Block { id, down } if id <= MAX_BLOCK_ID => {
            overlay(json!({"t": "block", "id": id, "down": down}))
        }
        ChildLine::Move { dx, dy }
            if dx.unsigned_abs() <= MAX_MOVE as u32 && dy.unsigned_abs() <= MAX_MOVE as u32 =>
        {
            overlay(json!({"t": "move", "dx": dx, "dy": dy}))
        }
        ChildLine::Click { down } => overlay(json!({"t": "click", "down": down})),
        ChildLine::Release => overlay(json!({"t": "release"})),
        ChildLine::Hotkey { ok } => Some(Forward {
            audience: Audience::PanelOnly,
            json: json!({"t": "hotkey", "ok": ok}).to_string(),
        }),
        // `stop` means the hotkey was used; the exit that follows is handled in `finish`
        _ => None,
    }
}

pub struct Live {
    pub tracking: Mutex<Tracking>,
    pub voice: Mutex<VoiceState>,
    pub events: broadcast::Sender<Event>,
    program: PathBuf,
    runner: Mutex<Runner>,
}

impl Live {
    pub fn new(program: PathBuf, events: broadcast::Sender<Event>) -> Live {
        Live {
            tracking: Mutex::new(Tracking::default()),
            voice: Mutex::new(VoiceState::default()),
            events,
            program,
            runner: Mutex::new(Runner::default()),
        }
    }

    pub fn emit(&self, audience: Audience, value: serde_json::Value) {
        let _ = self.events.send(Event {
            audience,
            text: value.to_string().into(),
        });
    }

    pub fn state(&self) -> String {
        state_json(*lock(&self.tracking), lock(&self.voice).on)
    }

    pub fn publish_state(&self) {
        let _ = self.events.send(Event {
            audience: Audience::Everyone,
            text: self.state().into(),
        });
    }

    pub fn set_switches(self: &Arc<Self>, kb: bool, mouse: bool) -> Result<(), String> {
        let mut runner = lock(&self.runner);
        runner.stop();
        if !kb && !mouse {
            return Ok(());
        }
        let mut args = Vec::new();
        if kb {
            args.push("--kb".into());
        }
        if mouse {
            args.push("--mouse".into());
        }
        let live = self.clone();
        let ended = self.clone();
        runner
            .start(
                &self.program,
                &args,
                MAX_LINE,
                || {
                    *lock(&self.tracking) = Tracking { kb, mouse };
                    self.publish_state();
                },
                move |line| {
                    if let Some(forward) = checked(line) {
                        let _ = live.events.send(Event {
                            audience: forward.audience,
                            text: forward.json.into(),
                        });
                    }
                },
                move || {
                    *lock(&ended.tracking) = Tracking::default();
                    ended.publish_state();
                    ended.emit(Audience::OverlayOnly, json!({"t":"release"}));
                },
            )
            .map_err(|_| "tracking could not start".into())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::settings::Settings;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;
    use std::thread;
    use std::time::{Duration, Instant};

    /// Writes a fake atorie-input: `body` runs after it has been started.
    fn fake_program(name: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("atorie-track-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("atorie-input");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn app_with(program: PathBuf) -> App {
        let path = std::env::temp_dir()
            .join(format!("atorie-track-settings-{}", std::process::id()))
            .join("settings.json");
        App::new(Settings::fresh(), path, program)
    }

    /// Collects frames until `done` says so, or gives up after 5 s.
    fn collect(
        rx: &mut broadcast::Receiver<Event>,
        done: impl Fn(&[String]) -> bool,
    ) -> Vec<String> {
        let mut got = Vec::new();
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end && !done(&got) {
            match rx.try_recv() {
                Ok(ev) => got.push(ev.text.to_string()),
                Err(_) => thread::sleep(Duration::from_millis(10)),
            }
        }
        got
    }

    // key order in serde_json::Value is sorted, so frames are compared as parsed values
    fn has(frames: &[String], want: serde_json::Value) -> bool {
        frames
            .iter()
            .any(|f| serde_json::from_str::<serde_json::Value>(f).ok() == Some(want.clone()))
    }

    #[test]
    fn child_lines_are_checked() {
        assert!(checked(r#"{"t":"block","id":4,"down":true}"#).is_some());
        assert!(checked(r#"{"t":"block","id":11,"down":true}"#).is_none());
        assert!(checked(r#"{"t":"move","dx":3,"dy":-2}"#).is_some());
        assert!(checked(r#"{"t":"move","dx":99999,"dy":0}"#).is_none());
        assert!(checked(r#"{"t":"click","down":true}"#).is_some());
        assert!(checked(r#"{"t":"release"}"#).is_some());
        assert!(checked(r#"{"t":"stop"}"#).is_none());
        let hotkey = checked(r#"{"t":"hotkey","ok":false}"#).unwrap();
        assert!(
            hotkey.audience == Audience::PanelOnly,
            "the shortcut warning is for the panel, not the overlay"
        );
        assert_eq!(
            checked(r#"{"t":"release"}"#).unwrap().audience,
            Audience::OverlayOnly
        );
        assert!(checked(r#"{"t":"keydown","code":"KeyA"}"#).is_none());
        assert!(checked("not json").is_none());
        assert!(checked(&format!(r#"{{"t":"release","pad":"{}"}}"#, "x".repeat(300))).is_none());
    }

    #[test]
    fn switching_on_forwards_lines_and_switching_off_releases() {
        let program = fake_program(
            "lines",
            r#"echo '{"t":"block","id":4,"down":true}'
echo '{"t":"block","id":99,"down":true}'
echo 'garbage'
echo '{"t":"move","dx":2,"dy":3}'
cat > /dev/null"#,
        );
        let app = app_with(program);
        let mut rx = app.subscribe();
        assert!(
            app.handle(
                crate::protocol::Role::Panel,
                r#"{"t":"track","kb":true,"mouse":true}"#
            )
            .is_none()
        );
        let got = collect(&mut rx, |g| g.iter().any(|t| t.contains(r#""move""#)));
        assert!(
            got.iter()
                .any(|t| t.contains(r#""t":"state""#) && t.contains(r#""kb":true"#))
        );
        assert!(has(&got, json!({"t": "block", "id": 4, "down": true})));
        assert!(has(&got, json!({"t": "move", "dx": 2, "dy": 3})));
        assert!(
            !got.iter().any(|t| t.contains(r#""id":99"#)),
            "an invalid block id must not be forwarded"
        );

        let started = Instant::now();
        app.handle(
            crate::protocol::Role::Panel,
            r#"{"t":"track","kb":false,"mouse":false}"#,
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "stopping took {:?}",
            started.elapsed()
        );
        let off = collect(&mut rx, |g| g.iter().any(|t| t.contains(r#""release""#)));
        assert!(has(&off, json!({"t": "release"})));
        assert!(
            off.iter()
                .any(|t| t.contains(r#""kb":false"#) && t.contains(r#""mouse":false"#))
        );
        assert!(app.snapshot(crate::protocol::Role::Overlay)[1].contains(r#""kb":false"#));
    }

    #[test]
    fn a_child_that_exits_on_its_own_turns_tracking_off_and_is_not_restarted() {
        let program = fake_program(
            "exits",
            r#"echo '{"t":"block","id":0,"down":true}'
exit 0"#,
        );
        let app = app_with(program);
        let mut rx = app.subscribe();
        app.handle(
            crate::protocol::Role::Panel,
            r#"{"t":"track","kb":true,"mouse":false}"#,
        );
        let got = collect(&mut rx, |g| g.iter().any(|t| t == r#"{"t":"release"}"#));
        assert!(
            got.iter().any(|t| t.contains(r#""kb":false"#)),
            "state must go off when the child exits"
        );
        thread::sleep(Duration::from_millis(300));
        assert!(app.snapshot(crate::protocol::Role::Overlay)[1].contains(r#""kb":false"#));
    }

    #[test]
    fn a_missing_program_is_an_error_and_tracking_stays_off() {
        let app = app_with(PathBuf::from("/nonexistent/atorie-input"));
        let reply = app.handle(
            crate::protocol::Role::Panel,
            r#"{"t":"track","kb":true,"mouse":false}"#,
        );
        assert!(reply.unwrap().contains("could not start"));
        assert!(app.snapshot(crate::protocol::Role::Overlay)[1].contains(r#""kb":false"#));
    }
}
