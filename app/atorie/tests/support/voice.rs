use super::*;
use crate::app::{App, Event};
use crate::protocol::Role;
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

fn profile() -> Profile {
    Profile {
        version: 1,
        mouth: MouthProfile {
            noise: -70.,
            lo: -42.,
            hi: -20.,
            vowels: [[0.; 12]; 5],
            sd: [1.; 12],
        },
        emotion: EmotionProfile {
            mean: [0.; 8],
            sd: [1.; 8],
        },
    }
}
#[test]
fn every_message_is_strictly_validated() {
    let config = Config {
        voice_mouth: 0.333,
        ..Config::default()
    };
    let command: Value = serde_json::from_str(&tune(&config)).unwrap();
    assert_eq!(command["mouth"], 0.33);
    assert!(decimals(&command));
    let valid = [
        json!({"t":"ready","emotion":"model"}),
        json!({"t":"mouth","open":0.62,"v":[0.7,0.1,0,0.2,0]}),
        json!({"t":"mood","mood":"happy","level":0.7,"arousal":0.4,"valence":0.6}),
        json!({"t":"laugh","on":true}),
        json!({"t":"meter","db":-31,"noise":-62,"speech":true}),
        json!({"t":"calib","step":"quiet","left":2.1,"ok":true}),
        json!({"t":"profile","data":profile()}),
        json!({"t":"fault","code":"lost"}),
        json!({"t":"mics","list":[{"id":"fake-id","name":"Invented Person","default":true}]}),
    ];
    for value in valid {
        assert!(Message::parse(&value.to_string()).is_some(), "{value}");
        let mut extra = value.clone();
        extra["private"] = json!("must be dropped");
        assert!(Message::parse(&extra.to_string()).is_none());
    }
    for value in [
        json!({"t":"ready","emotion":"unknown"}),
        json!({"t":"mouth","open":1.01,"v":[1,0,0,0,0]}),
        json!({"t":"mouth","open":0.123,"v":[1,0,0,0,0]}),
        json!({"t":"mouth","open":0.5,"v":[0,0,0,0,0]}),
        json!({"t":"mouth","open":0.5,"v":[1,0,0,0]}),
        json!({"t":"mood","mood":"auto","level":0,"arousal":0,"valence":0}),
        json!({"t":"mood","mood":"neutral","level":-0.1,"arousal":0,"valence":0}),
        json!({"t":"mood","mood":"sad","level":0,"arousal":1.1,"valence":0}),
        json!({"t":"laugh","on":1}),
        json!({"t":"meter","db":-91,"noise":-62,"speech":true}),
        json!({"t":"calib","step":"quiet","left":-1,"ok":true}),
        json!({"t":"calib","step":"done","left":1,"ok":true}),
        json!({"t":"fault","code":"transcript"}),
        json!({"t":"mics","list":vec![json!({"id":"x","name":"y","default":false});33]}),
    ] {
        assert!(Message::parse(&value.to_string()).is_none(), "{value}");
    }
    assert!(Message::parse("not json").is_none());
    assert!(
        Message::parse("{\"t\":\"meter\",\"db\":1e999,\"noise\":0,\"speech\":false}").is_none()
    );
    assert!(
        Message::parse(&format!(
            "{}{}",
            " ".repeat(256),
            r#"{"t":"laugh","on":true}"#
        ))
        .is_none()
    );
    let mut bad = serde_json::to_value(profile()).unwrap();
    for (pointer, value) in [
        ("/version", json!(2)),
        ("/mouth/hi", json!(-30.01)),
        ("/mouth/sd/0", json!(0)),
        ("/emotion/mean/0", json!("text")),
        ("/emotion/sd/0", json!(-1)),
        ("/mouth/noise", json!(-91)),
    ] {
        let mut candidate = bad.clone();
        *candidate.pointer_mut(pointer).unwrap() = value;
        assert!(Message::parse(&json!({"t":"profile","data":candidate}).to_string()).is_none());
    }
    bad["path"] = json!("private");
    assert!(Message::parse(&json!({"t":"profile","data":bad}).to_string()).is_none());
}

#[cfg(unix)]
mod processes {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Fixture {
        app: App,
        dir: PathBuf,
    }
    impl Fixture {
        fn new(voice: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "atorie-voice-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            for (name, body) in [
                ("atorie-voice", voice),
                (
                    "atorie-input",
                    "echo '{\"t\":\"block\",\"id\":4,\"down\":true}'\ncat >/dev/null",
                ),
            ] {
                let path = dir.join(name);
                std::fs::write(
                    &path,
                    format!("#!/bin/sh\ncd '{}'\n{body}\n", dir.display()),
                )
                .unwrap();
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            let app = App::new(
                Settings::fresh(),
                dir.join("settings.json"),
                dir.join("atorie-input"),
            );
            Self { app, dir }
        }
        fn send(&self, value: Value) {
            assert_eq!(self.app.handle(Role::Panel, &value.to_string()), None);
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.app.handle(Role::Panel, r#"{"t":"voice","on":false}"#);
            self.app
                .handle(Role::Panel, r#"{"t":"track","kb":false,"mouse":false}"#);
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
    fn collect(rx: &mut broadcast::Receiver<Event>, done: impl Fn(&[Event]) -> bool) -> Vec<Event> {
        collect_for(rx, Duration::from_secs(3), done)
    }
    fn collect_for(
        rx: &mut broadcast::Receiver<Event>,
        timeout: Duration,
        done: impl Fn(&[Event]) -> bool,
    ) -> Vec<Event> {
        let end = Instant::now() + timeout;
        let mut got = vec![];
        while !done(&got) && Instant::now() < end {
            match rx.try_recv() {
                Ok(ev) => got.push(ev),
                Err(_) => thread::sleep(Duration::from_millis(5)),
            }
        }
        assert!(done(&got), "timed out: {:?}", got);
        got
    }
    fn tag(event: &Event) -> String {
        serde_json::from_str::<Value>(&event.text).unwrap()["t"]
            .as_str()
            .unwrap()
            .into()
    }
    fn drain(rx: &mut broadcast::Receiver<Event>) -> Vec<Event> {
        let mut v = vec![];
        while let Ok(e) = rx.try_recv() {
            v.push(e)
        }
        v
    }
    fn tags(snapshot: Vec<String>) -> Vec<String> {
        snapshot
            .iter()
            .map(|s| {
                serde_json::from_str::<Value>(s).unwrap()["t"]
                    .as_str()
                    .unwrap()
                    .into()
            })
            .collect()
    }

    #[test]
    fn regression_slow_list_finishes_without_blocking_panel_commands() {
        let f = Fixture::new(
            r#"
if [ "$1" = '--list' ]; then
 sleep 0.7
 echo '{"t":"mics","list":[{"id":"invented-slow","name":"Invented Device","default":true}]}'
 exit 0
fi
cat >/dev/null
"#,
        );
        let mut rx = f.app.subscribe();
        let started = Instant::now();
        f.send(json!({"t":"mics"}));
        f.send(json!({"t":"set","patch":{"voiceHold":6}}));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "listing blocked the message handler"
        );
        let events = collect(&mut rx, |g| g.iter().any(|e| tag(e) == "mics"));
        assert!(started.elapsed() >= Duration::from_millis(650));
        assert!(events.iter().any(|e| tag(e) == "config"));
        let mics = events.iter().find(|e| tag(e) == "mics").unwrap();
        assert_eq!(mics.audience, Audience::PanelOnly);
        assert!(mics.text.contains("invented-slow"));
        assert!(!events.iter().any(|e| tag(e) == "error"));
        assert!(f.app.snapshot(Role::Overlay)[1].contains("\"voice\":false"));
    }

    #[test]
    fn regression_list_without_valid_output_reports_panel_error() {
        for body in ["exit 0", "echo invalid; exit 1"] {
            let f = Fixture::new(body);
            let mut rx = f.app.subscribe();
            f.send(json!({"t":"mics"}));
            let events = collect(&mut rx, |g| g.iter().any(|e| tag(e) == "error"));
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].audience, Audience::PanelOnly);
            assert!(!events[0].text.contains("timed out"));
        }
    }

    #[test]
    fn regression_hung_list_times_out_with_panel_error() {
        let f = Fixture::new("exec sleep 30");
        let mut rx = f.app.subscribe();
        let started = Instant::now();
        f.send(json!({"t":"mics"}));
        assert!(started.elapsed() < Duration::from_millis(500));
        let events = collect_for(&mut rx, Duration::from_secs(5), |g| {
            g.iter().any(|e| tag(e) == "error")
        });
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].audience, Audience::PanelOnly);
        assert!(events[0].text.contains("timed out"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    fn fault_recovery(mic_change: bool) {
        let fault = if mic_change { "no_mic" } else { "lost" };
        let f = Fixture::new(&format!(
            r#"
if [ -f healthy ]; then
 echo '{{"t":"ready","emotion":"basic"}}'
else
 echo '{{"t":"fault","code":"{fault}"}}'
fi
cat >/dev/null
"#
        ));
        let mut rx = f.app.subscribe();
        f.send(json!({"t":"voice","on":true}));
        collect(&mut rx, |g| {
            g.iter()
                .any(|e| tag(e) == "fault" && e.text.contains(fault))
        });
        if !mic_change {
            f.send(json!({"t":"voice","on":false}));
            assert!(
                f.app
                    .snapshot(Role::Panel)
                    .iter()
                    .any(|s| s.contains(fault))
            );
            drain(&mut rx);
        }
        std::fs::write(f.dir.join("healthy"), "").unwrap();
        if mic_change {
            f.send(json!({"t":"mic","id":"invented-fixed"}));
        } else {
            f.send(json!({"t":"voice","on":true}));
        }
        let events = collect(&mut rx, |g| g.iter().any(|e| tag(e) == "ready"));
        let fault_events: Vec<_> = events.iter().filter(|e| tag(e) == "fault").collect();
        assert_eq!(fault_events.len(), 1);
        assert_eq!(fault_events[0].audience, Audience::PanelOnly);
        assert_eq!(
            serde_json::from_str::<Value>(&fault_events[0].text).unwrap(),
            json!({"t":"fault","code":"none"})
        );
        let snapshot = f.app.snapshot(Role::Panel);
        let current: Value = serde_json::from_str(
            snapshot
                .iter()
                .find(|s| serde_json::from_str::<Value>(s).unwrap()["t"] == "fault")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(current["code"], "none");
        assert!(snapshot[1].contains("\"voice\":true"));
    }

    #[test]
    fn regression_fault_clears_on_off_on() {
        fault_recovery(false);
    }

    #[test]
    fn regression_fault_clears_on_mic_change() {
        fault_recovery(true);
    }

    #[test]
    fn messages_reach_exact_audiences_and_snapshot_matches_contract() {
        let p = json!({"t":"profile","data":profile()}).to_string();
        let f = Fixture::new(&format!(
            r#"
if [ "$1" = '--list' ]; then
 echo '{{"t":"mics","list":[{{"id":"invented-id","name":"Invented Person","default":true}}]}}'; exit 0
fi
echo '{{"t":"ready","emotion":"model"}}'
echo '{{"t":"mouth","open":0.62,"v":[0.7,0.1,0,0.2,0]}}'
echo '{{"t":"mood","mood":"happy","level":0.7,"arousal":0.4,"valence":0.6}}'
echo '{{"t":"laugh","on":true}}'
echo '{{"t":"meter","db":-31,"noise":-62,"speech":true}}'
echo '{{"t":"calib","step":"quiet","left":2.1,"ok":true}}'
echo '{{"t":"fault","code":"silent"}}'
echo '{p}'
echo '{{"t":"mics","list":[{{"id":"wrong-context","name":"Never","default":false}}]}}'
echo '{{"t":"mouth","open":2,"v":[1,0,0,0,0]}}'
echo '{{"t":"laugh","on":true,"text":"private"}}'
cat > commands
"#
        ));
        let mut rx = f.app.subscribe();
        assert_eq!(
            tags(f.app.snapshot(Role::Panel)),
            [
                "config",
                "state",
                "presets",
                "fault",
                "mics",
                "voiceprofile"
            ]
        );
        assert_eq!(tags(f.app.snapshot(Role::Overlay)), ["config", "state"]);
        assert!(!f.dir.join("commands").exists());
        f.send(json!({"t":"voice","on":true}));
        let events = collect(&mut rx, |g| g.iter().any(|e| tag(e) == "voiceprofile"));
        for (t, a) in [
            ("state", Audience::Everyone),
            ("ready", Audience::PanelOnly),
            ("mouth", Audience::OverlayOnly),
            ("mood", Audience::Everyone),
            ("laugh", Audience::Everyone),
            ("meter", Audience::PanelOnly),
            ("calib", Audience::PanelOnly),
            ("fault", Audience::PanelOnly),
            ("voiceprofile", Audience::PanelOnly),
        ] {
            assert_eq!(
                events.iter().find(|e| tag(e) == t).unwrap().audience,
                a,
                "{t}"
            );
        }
        assert!(
            !events
                .iter()
                .any(|e| tag(e) == "profile" || tag(e) == "mics" || e.text.contains("private"))
        );
        assert_eq!(events.iter().filter(|e| tag(e) == "mouth").count(), 1);
        assert_eq!(
            tags(f.app.snapshot(Role::Overlay)),
            ["config", "state", "mood", "laugh"]
        );
        assert_eq!(
            tags(f.app.snapshot(Role::Panel)),
            [
                "config",
                "state",
                "mood",
                "laugh",
                "presets",
                "ready",
                "fault",
                "mics",
                "voiceprofile"
            ]
        );
        f.send(json!({"t":"mics"}));
        let list = collect(&mut rx, |g| g.iter().any(|e| tag(e) == "mics"));
        assert_eq!(list[0].audience, Audience::PanelOnly);
        assert!(list[0].text.contains("Invented Person"));
        assert!(
            !f.app
                .snapshot(Role::Overlay)
                .join("")
                .contains("invented-id")
        );
        f.send(json!({"t":"voice","on":false}));
        let off = drain(&mut rx);
        assert!(
            off.iter()
                .any(|e| tag(e) == "hush" && e.audience == Audience::OverlayOnly)
        );
        assert!(!off.iter().any(|e| tag(e) == "release"));
        assert_eq!(
            tags(f.app.snapshot(Role::Panel)),
            [
                "config",
                "state",
                "presets",
                "fault",
                "mics",
                "voiceprofile"
            ]
        );
        assert!(f.app.snapshot(Role::Panel).join("").contains("silent"));
        let saved = crate::settings::open(&f.dir).unwrap();
        assert_eq!(saved.profile, Some(profile()));
        let reopened = App::new(
            saved,
            f.dir.join("settings.json"),
            f.dir.join("atorie-input"),
        );
        assert!(reopened.snapshot(Role::Overlay)[1].contains("\"voice\":false"));
        assert_eq!(tags(reopened.snapshot(Role::Overlay)), ["config", "state"]);
    }

    #[test]
    fn stopping_either_child_preserves_the_other_and_crash_hushes() {
        let f = Fixture::new(
            "echo '{\"t\":\"ready\",\"emotion\":\"model\"}'\nwhile read line; do case \"$line\" in *'\"op\":\"start\"'*) exit 3;; esac; done",
        );
        let mut rx = f.app.subscribe();
        f.send(json!({"t":"track","kb":true,"mouse":false}));
        collect(&mut rx, |g| g.iter().any(|e| tag(e) == "block"));
        f.send(json!({"t":"voice","on":true}));
        collect(&mut rx, |g| g.iter().any(|e| tag(e) == "ready"));
        f.send(json!({"t":"voice","on":false}));
        let off = drain(&mut rx);
        assert!(!off.iter().any(|e| tag(e) == "release"));
        let state: Value = serde_json::from_str(&f.app.snapshot(Role::Overlay)[1]).unwrap();
        assert_eq!(state["kb"], true);
        assert_eq!(state["voice"], false);
        f.send(json!({"t":"voice","on":true}));
        collect(&mut rx, |g| g.iter().any(|e| tag(e) == "ready"));
        f.send(json!({"t":"track","kb":false,"mouse":false}));
        let off = drain(&mut rx);
        assert!(off.iter().any(|e| tag(e) == "release"));
        assert!(!off.iter().any(|e| tag(e) == "hush"));
        assert!(f.app.snapshot(Role::Overlay)[1].contains("\"voice\":true"));
        f.send(json!({"t":"track","kb":true,"mouse":true}));
        collect(&mut rx, |g| g.iter().any(|e| tag(e) == "block"));
        f.send(json!({"t":"calibrate","op":"start"}));
        let crash = collect(&mut rx, |g| {
            g.iter()
                .any(|e| tag(e) == "state" && e.text.contains("\"voice\":false"))
        });
        assert!(crash.iter().any(|e| tag(e) == "hush"));
        assert!(!crash.iter().any(|e| tag(e) == "release"));
        let state: Value = serde_json::from_str(&f.app.snapshot(Role::Overlay)[1]).unwrap();
        assert_eq!(state["kb"], true);
        assert_eq!(state["mouse"], true);
    }

    #[test]
    fn tune_profile_calibration_mic_restart_and_reset() {
        let f = Fixture::new(
            "echo start >> starts\nprintf '%s\\n' \"$@\" >> args\necho '{\"t\":\"ready\",\"emotion\":\"basic\"}'\ncat >> commands",
        );
        std::fs::write(f.dir.join("sensevoice-small.int8.onnx"), b"fake").unwrap();
        {
            let mut settings = lock(&f.app.settings);
            settings.profile = Some(profile());
        }
        let mut rx = f.app.subscribe();
        f.send(json!({"t":"voice","on":true}));
        collect(&mut rx, |g| g.iter().any(|e| tag(e) == "ready"));
        f.send(json!({"t":"set","patch":{"voiceHold":6,"voiceAllow":{"sad":0}}}));
        f.send(json!({"t":"calibrate","op":"start"}));
        f.send(json!({"t":"calibrate","op":"cancel"}));
        f.send(json!({"t":"mic","id":"invented-mic"}));
        collect(&mut rx, |g| g.iter().any(|e| tag(e) == "ready"));
        f.send(json!({"t":"calibrate","op":"reset"}));
        collect(&mut rx, |g| g.iter().any(|e| tag(e) == "ready"));
        f.send(json!({"t":"voice","on":false}));
        assert_eq!(
            std::fs::read_to_string(f.dir.join("starts"))
                .unwrap()
                .lines()
                .count(),
            3
        );
        let args = std::fs::read_to_string(f.dir.join("args")).unwrap();
        assert!(args.contains("--model\n"));
        assert!(args.contains("sensevoice-small.int8.onnx"));
        assert_eq!(args.matches("invented-mic").count(), 2);
        let commands: Vec<Value> = std::fs::read_to_string(f.dir.join("commands"))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(commands.iter().filter(|v| v["t"] == "tune").count(), 4);
        assert_eq!(commands.iter().filter(|v| v["t"] == "profile").count(), 2);
        assert_eq!(
            commands[0],
            serde_json::from_str::<Value>(&tune(&Config::default())).unwrap()
        );
        assert_eq!(commands[1], json!({"t":"profile","data":profile()}));
        assert_eq!(commands[2]["hold"], 6.0);
        assert!(
            !commands[2]["allow"]
                .as_array()
                .unwrap()
                .contains(&json!("sad"))
        );
        assert_eq!(commands[3], json!({"t":"calibrate","op":"start"}));
        assert_eq!(commands[4], json!({"t":"calibrate","op":"cancel"}));
        let saved = crate::settings::open(&f.dir).unwrap();
        assert_eq!(saved.mic, "invented-mic");
        assert!(saved.profile.is_none());
    }

    #[test]
    fn basic_rules_invalid_transport_and_overlay_commands_are_dropped() {
        let f = Fixture::new(
            r#"
echo '{"t":"ready","emotion":"basic"}'
echo '{"t":"mood","mood":"angry","level":1,"arousal":1,"valence":-1}'
echo '{"t":"mood","mood":"hype","level":1,"arousal":1,"valence":0.1}'
echo '{"t":"laugh","on":true}'
printf '%17000s\n' x
printf '\377\n'
echo '{"t":"mood","mood":"hype","level":1,"arousal":1,"valence":0}'
echo '{"t":"meter","db":-31,"noise":-62,"speech":true}'
cat >/dev/null
"#,
        );
        assert_eq!(
            f.app.handle(Role::Overlay, r#"{"t":"voice","on":true}"#),
            None
        );
        assert_eq!(f.app.handle(Role::Overlay, r#"{"t":"mics"}"#), None);
        assert!(!f.dir.join("commands").exists());
        let mut rx = f.app.subscribe();
        f.send(json!({"t":"voice","on":true}));
        let events = collect(&mut rx, |g| g.iter().any(|e| tag(e) == "meter"));
        assert_eq!(events.iter().filter(|e| tag(e) == "mood").count(), 1);
        assert!(!events.iter().any(|e| tag(e) == "laugh"));
        let mood = events.iter().find(|e| tag(e) == "mood").unwrap();
        assert!(mood.text.contains("hype"));
        assert_eq!(f.app.snapshot(Role::Overlay).len(), 4);
    }

    #[test]
    fn snapshots_default_mood_and_laugh_and_failed_start() {
        let f = Fixture::new("cat >/dev/null");
        f.send(json!({"t":"voice","on":true}));
        let snapshot = f.app.snapshot(Role::Overlay);
        assert_eq!(
            serde_json::from_str::<Value>(&snapshot[2]).unwrap(),
            neutral()
        );
        assert_eq!(
            serde_json::from_str::<Value>(&snapshot[3]).unwrap(),
            json!({"t":"laugh","on":false})
        );
        f.send(json!({"t":"voice","on":false}));
        std::fs::remove_file(f.dir.join("atorie-voice")).unwrap();
        assert!(
            f.app
                .handle(Role::Panel, r#"{"t":"voice","on":true}"#)
                .unwrap()
                .contains("could not start")
        );
        assert!(f.app.snapshot(Role::Overlay)[1].contains("\"voice\":false"));
    }

    #[test]
    fn reset_cannot_be_undone_by_final_old_child_profile() {
        let p = json!({"t":"profile","data":profile()});
        let f = Fixture::new(&format!(
            "echo '{{\"t\":\"ready\",\"emotion\":\"model\"}}'\ncat >/dev/null\necho '{p}'"
        ));
        let mut rx = f.app.subscribe();
        f.send(json!({"t":"voice","on":true}));
        collect(&mut rx, |g| g.iter().any(|e| tag(e) == "ready"));
        f.send(json!({"t":"calibrate","op":"reset"}));
        assert!(crate::settings::open(&f.dir).unwrap().profile.is_none());
        assert!(!f.app.snapshot(Role::Panel).last().unwrap().contains("true"));
    }

    #[test]
    fn uncooperative_voice_is_killed_after_grace_and_tracking_stays_on() {
        let f = Fixture::new("echo '{\"t\":\"ready\",\"emotion\":\"model\"}'\nexec sleep 30");
        let mut rx = f.app.subscribe();
        f.send(json!({"t":"track","kb":true,"mouse":false}));
        collect(&mut rx, |g| g.iter().any(|e| tag(e) == "block"));
        f.send(json!({"t":"voice","on":true}));
        collect(&mut rx, |g| g.iter().any(|e| tag(e) == "ready"));
        let started = Instant::now();
        f.send(json!({"t":"voice","on":false}));
        assert!(started.elapsed() >= Duration::from_millis(450));
        assert!(started.elapsed() < Duration::from_secs(2));
        let off = drain(&mut rx);
        assert!(off.iter().any(|e| tag(e) == "hush"));
        assert!(!off.iter().any(|e| tag(e) == "release"));
        assert!(f.app.snapshot(Role::Overlay)[1].contains("\"kb\":true"));
    }

    #[test]
    fn export_and_presets_never_contain_private_settings() {
        let f = Fixture::new("cat >/dev/null");
        {
            let mut settings = lock(&f.app.settings);
            settings.mic = "private-mic-id".into();
            settings.profile = Some(profile());
        }
        f.send(json!({"t":"preset","op":"save","name":"stream"}));
        let s = crate::settings::open(&f.dir).unwrap();
        assert_eq!(s.mic, "private-mic-id");
        assert_eq!(s.profile, Some(profile()));
        let preset = serde_json::to_string(&s.presets).unwrap();
        assert!(!preset.contains("private-mic-id"));
        assert!(!preset.contains("profile"));
        let exported = crate::export::build(
            include_str!("../../../../overlay/index.html"),
            include_str!("../../../../overlay/options.js"),
            include_str!("../../../../overlay/vendor/three.min.js"),
            &f.app.config(),
        )
        .unwrap();
        assert!(!exported.contains("private-mic-id"));
        let json = exported
            .split("window.ATORIE_EXPORT=")
            .nth(1)
            .unwrap()
            .split(";</script>")
            .next()
            .unwrap();
        let config: Value = serde_json::from_str(json).unwrap();
        assert!(config.get("mic").is_none());
        assert!(config.get("profile").is_none());
        assert!(!json.contains("vowels"));
    }
}
