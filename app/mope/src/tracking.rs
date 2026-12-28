//! Keyboard and mouse tracking. Runs `mope-input` while a switch is on and forwards only lines
//! that pass the checks below. This module contains no input code: it only reads the child's stdout.
//! Rules: `.agents/plans/mope-v1.md` (unit 4). Tracking is never restored after a restart.

use crate::app::{Audience, Event};
use crate::protocol::{Tracking, state_json};
use serde::Deserialize;
use serde_json::json;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

const MAX_LINE: usize = 256;
const MAX_BLOCK_ID: u8 = 10;
const MAX_MOVE: i32 = 10_000;
const STOP_GRACE: Duration = Duration::from_millis(500);
const KILL_WAIT: Duration = Duration::from_secs(2);

/// The child's lines. Anything else is dropped.
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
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
        ChildLine::Move { dx, dy } if dx.abs() <= MAX_MOVE && dy.abs() <= MAX_MOVE => {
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

struct Running {
    generation: u64,
    stdin: Option<ChildStdin>,
    child: Arc<Mutex<Child>>,
    exited: Arc<AtomicBool>,
}

/// Shared by the app and the reader threads.
pub struct Live {
    pub tracking: Mutex<Tracking>,
    pub events: broadcast::Sender<Event>,
    program: PathBuf,
    running: Mutex<Option<Running>>,
    next_gen: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Live {
    pub fn new(program: PathBuf, events: broadcast::Sender<Event>) -> Live {
        Live {
            tracking: Mutex::new(Tracking::default()),
            events,
            program,
            running: Mutex::new(None),
            next_gen: AtomicU64::new(0),
        }
    }

    /// Sets both switches. Any running child is stopped first. Both off means the child is not running.
    pub fn set_switches(self: &Arc<Self>, kb: bool, mouse: bool) -> Result<(), String> {
        self.stop();
        if !kb && !mouse {
            return Ok(());
        }
        let mut args = Vec::new();
        if kb {
            args.push("--kb");
        }
        if mouse {
            args.push("--mouse");
        }
        let mut child = match Command::new(&self.program)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(e) => return Err(format!("tracking could not start: {e}")),
        };
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("stdout is piped");
        let generation = self.next_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let child = Arc::new(Mutex::new(child));
        let exited = Arc::new(AtomicBool::new(false));
        *lock(&self.running) = Some(Running {
            generation,
            stdin,
            child: child.clone(),
            exited: exited.clone(),
        });
        self.publish_tracking(Tracking { kb, mouse });

        let live = self.clone();
        thread::spawn(move || read_loop(live, generation, stdout, child, exited));
        Ok(())
    }

    /// Asks the child to exit (closing its stdin), gives it 500 ms, then kills it. Returns once it has exited.
    fn stop(&self) {
        let Some(mut running) = lock(&self.running).take() else {
            return;
        };
        drop(running.stdin.take());
        let deadline = Instant::now() + STOP_GRACE;
        while !running.exited.load(Ordering::SeqCst) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        if !running.exited.load(Ordering::SeqCst) {
            let _ = lock(&running.child).kill();
        }
        let kill_deadline = Instant::now() + KILL_WAIT;
        while !running.exited.load(Ordering::SeqCst) && Instant::now() < kill_deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn forward(&self, generation: u64, forward: Forward) {
        let running = lock(&self.running);
        if running.as_ref().is_some_and(|r| r.generation == generation) {
            let _ = self.events.send(Event {
                audience: forward.audience,
                text: forward.json.into(),
            });
        }
    }

    /// The child has exited, for any reason: let go of everything, switch tracking off, and do not restart.
    fn finish(&self, generation: u64) {
        {
            let mut running = lock(&self.running);
            if running.as_ref().is_some_and(|r| r.generation == generation) {
                *running = None;
            }
        }
        self.publish_tracking(Tracking::default());
        let _ = self.events.send(Event {
            audience: Audience::OverlayOnly,
            text: json!({"t": "release"}).to_string().into(),
        });
    }

    fn publish_tracking(&self, state: Tracking) {
        *lock(&self.tracking) = state;
        let _ = self.events.send(Event {
            audience: Audience::Everyone,
            text: state_json(state).into(),
        });
    }
}

fn read_loop(
    live: Arc<Live>,
    generation: u64,
    stdout: ChildStdout,
    child: Arc<Mutex<Child>>,
    exited: Arc<AtomicBool>,
) {
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        if let Some(forward) = checked(&line) {
            live.forward(generation, forward);
        }
    }
    let _ = lock(&child).wait();
    live.finish(generation);
    exited.store(true, Ordering::SeqCst);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::settings::Settings;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;

    /// Writes a fake mope-input: `body` runs after it has been started.
    fn fake_program(name: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mope-track-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mope-input");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn app_with(program: PathBuf) -> App {
        let path = std::env::temp_dir()
            .join(format!("mope-track-settings-{}", std::process::id()))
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
        let app = app_with(PathBuf::from("/nonexistent/mope-input"));
        let reply = app.handle(
            crate::protocol::Role::Panel,
            r#"{"t":"track","kb":true,"mouse":false}"#,
        );
        assert!(reply.unwrap().contains("could not start"));
        assert!(app.snapshot(crate::protocol::Role::Overlay)[1].contains(r#""kb":false"#));
    }
}
