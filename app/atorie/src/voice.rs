//! Voice's numeric wire boundary and process lifecycle. Private metadata never becomes Config.
use crate::app::Audience;
use crate::child::{Runner, lock};
use crate::config::Config;
use crate::settings::Settings;
use crate::tracking::Live;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const LIST_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MouthProfile {
    noise: f64,
    lo: f64,
    hi: f64,
    vowels: [[f64; 12]; 5],
    sd: [f64; 12],
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EmotionProfile {
    mean: [f64; 8],
    sd: [f64; 8],
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    version: u8,
    mouth: MouthProfile,
    emotion: EmotionProfile,
}
fn range(x: f64, lo: f64, hi: f64) -> bool {
    x.is_finite() && (lo..=hi).contains(&x)
}
fn decimals(v: &Value) -> bool {
    match v {
        Value::Number(n) => n
            .as_f64()
            .is_some_and(|x| x.is_finite() && x == (x * 100.).round() / 100.),
        Value::Array(a) => a.iter().all(decimals),
        Value::Object(o) => o.values().all(decimals),
        _ => true,
    }
}
impl Profile {
    pub fn valid(&self) -> bool {
        self.version == 1
            && [self.mouth.noise, self.mouth.lo, self.mouth.hi]
                .iter()
                .all(|x| range(*x, -90., 0.))
            && self.mouth.hi - self.mouth.lo >= 12. - 0.00001
            && self
                .mouth
                .vowels
                .iter()
                .flatten()
                .chain(&self.emotion.mean)
                .all(|x| range(*x, -10000., 10000.))
            && self.mouth.sd.iter().all(|x| range(*x, 0.000001, 10000.))
            && self.emotion.sd.iter().all(|x| range(*x, 0., 10000.))
            && serde_json::to_value(self).is_ok_and(|v| {
                decimals(&v) && json!({"t":"profile","data":v}).to_string().len() <= 4096
            })
    }
}
pub fn valid_mic(id: &str) -> bool {
    !id.is_empty() && id.len() <= 16384 && !id.contains('\0')
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mic {
    id: String,
    name: String,
    default: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
pub enum Message {
    Ready {
        emotion: String,
    },
    Mouth {
        open: f64,
        v: [f64; 5],
    },
    Mood {
        mood: String,
        level: f64,
        arousal: f64,
        valence: f64,
    },
    Laugh {
        on: bool,
    },
    Meter {
        db: f64,
        noise: f64,
        speech: bool,
    },
    Calib {
        step: String,
        left: f64,
        ok: bool,
    },
    Profile {
        data: Box<Profile>,
    },
    Fault {
        code: String,
    },
    Mics {
        list: Vec<Mic>,
    },
}
impl Message {
    pub fn parse(line: &str) -> Option<Self> {
        if line.len() > 16384 {
            return None;
        }
        let m: Self = serde_json::from_str(line).ok()?;
        let valid = match &m {
            Self::Ready { emotion } => ["model", "basic"].contains(&emotion.as_str()),
            Self::Mouth { open, v } => {
                range(*open, 0., 1.)
                    && v.iter().all(|x| range(*x, 0., 1.))
                    && (v.iter().sum::<f64>() - 1.).abs() <= 0.011
            }
            Self::Mood {
                mood,
                level,
                arousal,
                valence,
            } => {
                ["neutral", "happy", "hype", "angry", "sad", "surprised"].contains(&mood.as_str())
                    && range(*level, 0., 1.)
                    && range(*arousal, -1., 1.)
                    && range(*valence, -1., 1.)
            }
            Self::Laugh { .. } => true,
            Self::Meter { db, noise, .. } => range(*db, -90., 0.) && range(*noise, -90., 0.),
            Self::Calib { step, left, .. } => {
                [
                    "quiet", "talk", "aa", "ih", "ou", "ee", "oh", "done", "failed",
                ]
                .contains(&step.as_str())
                    && range(*left, 0., 10.)
                    && (!["done", "failed"].contains(&step.as_str()) || *left == 0.)
            }
            Self::Profile { data } => data.valid(),
            Self::Fault { code } => [
                "none",
                "no_mic",
                "lost",
                "busy",
                "denied",
                "silent",
                "model_bad",
            ]
            .contains(&code.as_str()),
            Self::Mics { list } => list.len() <= 32 && list.iter().all(|m| valid_mic(&m.id)),
        };
        let size_ok = match &m {
            Self::Profile { .. } => line.len() <= 4096,
            Self::Mics { .. } => true,
            _ => line.len() < 256,
        };
        (valid && size_ok && decimals(&serde_json::to_value(&m).ok()?)).then_some(m)
    }
}

pub struct VoiceState {
    pub on: bool,
    pub mood: Value,
    pub laugh: Value,
    pub ready: Option<Value>,
    pub fault: Value,
    pub mics: Vec<Mic>,
}
impl Default for VoiceState {
    fn default() -> Self {
        Self {
            on: false,
            mood: neutral(),
            laugh: json!({"t":"laugh","on":false}),
            ready: None,
            fault: json!({"t":"fault","code":"none"}),
            mics: Vec::new(),
        }
    }
}
fn neutral() -> Value {
    json!({"t":"mood","mood":"neutral","level":0,"arousal":0,"valence":0})
}
pub fn tune(config: &Config) -> String {
    let round = |value: f64| (value * 100.).round() / 100.;
    json!({"t":"tune","gate":round(config.voice_gate),"mouth":round(config.voice_mouth),"mood":config.voice_mood,"sense":round(config.voice_sense),"hold":round(config.voice_hold),"allow":config.voice_allow.iter().filter(|(_,v)| **v == 1).map(|(k,_)| k).collect::<Vec<_>>()}).to_string()
}
pub fn mics(state: &VoiceState, selected: &str) -> Value {
    json!({"t":"mics","list":state.mics,"selected":selected})
}
pub fn profile_saved(settings: &Settings) -> Value {
    json!({"t":"voiceprofile","saved":settings.profile.is_some()})
}

pub struct Voice {
    program: PathBuf,
    model: PathBuf,
    runner: Mutex<Runner>,
    listing: Mutex<Option<JoinHandle<()>>>,
    live: Arc<Live>,
    settings: Arc<Mutex<Settings>>,
    path: PathBuf,
}
impl Voice {
    pub fn new(
        program: PathBuf,
        live: Arc<Live>,
        settings: Arc<Mutex<Settings>>,
        path: PathBuf,
    ) -> Self {
        let model = program.with_file_name("sensevoice-small.int8.onnx");
        Self {
            program,
            model,
            runner: Mutex::default(),
            listing: Mutex::default(),
            live,
            settings,
            path,
        }
    }
    pub fn set(&self, on: bool) -> Result<(), String> {
        let mut runner = lock(&self.runner);
        if lock(&self.live.voice).on == on {
            return Ok(());
        }
        runner.stop();
        if !on {
            return Ok(());
        }
        self.start(&mut runner)
    }
    fn start(&self, runner: &mut Runner) -> Result<(), String> {
        let settings = lock(&self.settings).clone();
        let mut args = vec!["--mic".into(), settings.mic.clone()];
        if self.model.is_file() {
            args.extend(["--model".into(), self.model.to_string_lossy().into_owned()]);
        }
        let live = self.live.clone();
        let ended = live.clone();
        let saved = self.settings.clone();
        let path = self.path.clone();
        runner
            .start(
                &self.program,
                &args,
                16384,
                || {
                    let fault = json!({"t":"fault","code":"none"});
                    {
                        let mut state = lock(&self.live.voice);
                        state.on = true;
                        state.fault = fault.clone();
                    }
                    self.live.publish_state();
                    self.live.emit(Audience::PanelOnly, fault);
                },
                move |line| receive(&live, &saved, &path, line),
                move || {
                    {
                        let mut state = lock(&ended.voice);
                        state.on = false;
                        state.mood = neutral();
                        state.laugh = json!({"t":"laugh","on":false});
                        state.ready = None;
                    }
                    ended.emit(Audience::OverlayOnly, json!({"t":"hush"}));
                    ended.publish_state();
                },
            )
            .map_err(|_| "voice could not start".to_string())?;
        runner.send(&tune(&settings.config))?;
        if let Some(data) = settings.profile {
            runner.send(&json!({"t":"profile","data":data}).to_string())?;
        }
        Ok(())
    }
    /// Drain the old child before changing private settings, so its final profile cannot undo reset.
    pub fn restart_after(&self, change: impl FnOnce() -> Option<String>) -> Option<String> {
        let mut runner = lock(&self.runner);
        let on = lock(&self.live.voice).on;
        runner.stop();
        let reply = change();
        let started = if on { self.start(&mut runner) } else { Ok(()) };
        reply.or_else(|| started.err().map(|m| crate::protocol::error_json(&m)))
    }
    pub fn retune(&self) -> Result<(), String> {
        let runner = lock(&self.runner);
        if lock(&self.live.voice).on {
            runner.send(&tune(&lock(&self.settings).config))?;
        }
        Ok(())
    }
    pub fn calibrate(&self, op: &str) -> Result<(), String> {
        lock(&self.runner).send(&json!({"t":"calibrate","op":op}).to_string())
    }
    pub fn list(&self) -> Result<(), String> {
        let mut listing = lock(&self.listing);
        if listing.as_ref().is_some_and(|job| !job.is_finished()) {
            return Ok(());
        }
        if let Some(job) = listing.take() {
            let _ = job.join();
        }
        let live = self.live.clone();
        let settings = self.settings.clone();
        let program = self.program.clone();
        *listing = Some(
            thread::Builder::new()
                .name("atorie-mics".into())
                .spawn(move || {
                    let mut runner = Runner::default();
                    let received = Arc::new(AtomicBool::new(false));
                    let seen = received.clone();
                    let output = live.clone();
                    let started = runner.start(
                        &program,
                        &["--list".into()],
                        16384,
                        || {},
                        move |line| {
                            if seen.load(Ordering::SeqCst) {
                                return;
                            }
                            if let Some(Message::Mics { list }) = Message::parse(line) {
                                seen.store(true, Ordering::SeqCst);
                                let selected = lock(&settings).mic.clone();
                                let mut state = lock(&output.voice);
                                state.mics = list;
                                output.emit(Audience::PanelOnly, mics(&state, &selected));
                            }
                        },
                        || {},
                    );
                    let error = if started.is_err() {
                        Some("microphone list could not start")
                    } else if !runner.wait(LIST_TIMEOUT) {
                        Some("microphone list timed out")
                    } else if !received.load(Ordering::SeqCst) {
                        Some("microphone list returned no valid response")
                    } else {
                        None
                    };
                    if let Some(message) = error {
                        live.emit(Audience::PanelOnly, json!({"t":"error","message":message}));
                    }
                })
                .map_err(|_| "microphone list could not start".to_string())?,
        );
        Ok(())
    }
}

fn receive(live: &Live, saved: &Mutex<Settings>, path: &std::path::Path, line: &str) {
    let Some(message) = Message::parse(line) else {
        return;
    };
    let value = serde_json::to_value(&message).expect("voice message serializes");
    let mut state = lock(&live.voice);
    if state
        .ready
        .as_ref()
        .is_some_and(|r| r["emotion"] == "basic")
        && (matches!(&message, Message::Laugh { .. })
            || matches!(&message, Message::Mood { mood, valence, .. }
                if !["neutral", "hype"].contains(&mood.as_str()) || *valence != 0.))
    {
        return;
    }
    let audience = match message {
        Message::Ready { .. } => {
            state.ready = Some(value.clone());
            Audience::PanelOnly
        }
        Message::Mouth { .. } => Audience::OverlayOnly,
        Message::Mood { .. } => {
            state.mood = value.clone();
            Audience::Everyone
        }
        Message::Laugh { .. } => {
            state.laugh = value.clone();
            Audience::Everyone
        }
        Message::Fault { .. } => {
            state.fault = value.clone();
            Audience::PanelOnly
        }
        Message::Meter { .. } | Message::Calib { .. } => Audience::PanelOnly,
        Message::Mics { .. } => return,
        Message::Profile { data } => {
            drop(state);
            let mut guard = lock(saved);
            let mut next = guard.clone();
            next.profile = Some(*data);
            if next.save(path).is_ok() {
                *guard = next;
                live.emit(Audience::PanelOnly, profile_saved(&guard));
            } else {
                live.emit(
                    Audience::PanelOnly,
                    json!({"t":"error","message":"could not save voice profile"}),
                );
            }
            return;
        }
    };
    live.emit(audience, value);
}

impl Drop for Voice {
    fn drop(&mut self) {
        lock(&self.runner).stop();
        if let Some(job) = lock(&self.listing).take() {
            let _ = job.join();
        }
    }
}

#[cfg(test)]
#[path = "../tests/support/voice.rs"]
mod tests;
