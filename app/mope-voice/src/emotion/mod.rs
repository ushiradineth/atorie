//! T4 owns this directory. All methods, including model load and baseline fitting,
//! execute on the emotion worker, never on the mouth thread. Decode no model text.
use crate::{
    audio::Block,
    wire::{Mode, Mood, Tune, range},
};
use serde::{Deserialize, Serialize};
use std::path::Path;
mod baseline;
mod budget;
mod checksum;
mod features;
mod model;
mod rules;
use baseline::Baseline;
use budget::Budget;
use model::{Classifier, SenseVoice};
use rules::{Params, Rules};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Feature order: loud, pitch, high, H, S, A, N, U. Basic uses the first three.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfilePart {
    pub mean: [f32; 8],
    pub sd: [f32; 8],
}
impl Default for ProfilePart {
    fn default() -> Self {
        Self {
            mean: [0.; 8],
            sd: [1.; 8],
        }
    }
}
impl ProfilePart {
    pub fn valid(&self) -> bool {
        self.mean.iter().all(|x| range(*x, -10000., 10000.))
            && self.sd.iter().all(|x| range(*x, 0., 10000.))
    }
}
#[derive(Clone, Debug)]
pub struct SpeechBlock {
    pub block: Block,
    pub speech: bool,
}
/// A complete current state; None from process means it has not changed. Engine retains
/// the last state for the non-neutral heartbeat. Basic must never set laugh or valence.
#[derive(Clone, Debug)]
pub struct Output {
    pub mood: Mood,
    /// Finite mood intensity in 0..1; neutral has level 0.
    pub level: f32,
    /// Finite, unclamped score used by the mood rules. The engine clamps only the wire value.
    pub arousal: f32,
    /// Finite, unclamped score; always zero in basic mode. Clamped only on the wire.
    pub valence: f32,
    pub laugh: bool,
}
impl Default for Output {
    fn default() -> Self {
        Self {
            mood: Mood::Neutral,
            level: 0.,
            arousal: 0.,
            valence: 0.,
            laugh: false,
        }
    }
}
/// Stable engine seam. process consumes contiguous sample-stamped blocks and must detect
/// gaps (bounded worker queue can drop blocks). Compute elapsed time from sample offsets.
pub trait Processor: Send {
    fn mode(&self) -> Mode;
    fn process(&mut self, block: &Block, speech: bool) -> Option<Output>;
    fn tune(&mut self, tune: &Tune);
    fn load_profile(&mut self, profile: Option<&ProfilePart>);
    /// Fit feature means/sds from complete talk audio with speech flags. Preserve gaps
    /// and the >=1.2 s speech guard when extracting windows. Do not mutate the active baseline.
    fn fit_baseline(&mut self, talk: &[SpeechBlock]) -> Option<ProfilePart>;
}
/// Run cost assumed for fast replay and for the normal-PC evaluation (plan section 3).
pub(super) const NORMAL_COST: Duration = Duration::from_millis(200);

/// Run cost. Live measures each run's wall time; replay and tests use a fixed cost so that
/// the cadence is the same on every machine.
#[derive(Clone, Copy, Debug)]
pub(super) enum Cost {
    Measured,
    Simulated(Duration),
}

/// All audio is a bounded, temporary three-second window on the emotion worker.
/// Analysis runs on an audio-time schedule: after a run costing c, the next may start
/// after max(1 s, 5c). Processing a block never sleeps, so skipped windows cost nothing.
pub struct Emotion {
    classifier: Option<Box<dyn Classifier>>,
    baseline: Baseline,
    rules: Rules,
    tune: Tune,
    window: VecDeque<SpeechBlock>,
    end: Option<u64>,
    /// Audio time (samples) at which the next analysis may start.
    next: u64,
    /// Audio time at which the last analysed window ended.
    last_run: Option<u64>,
    /// Spacing of analysed windows, samples: max(1 s, 5 x the last run's cost).
    period: u64,
    last_speech: u64,
    speech_since_update: u64,
    budget: Budget,
    cost: Cost,
    /// Time spent loading the model. Charged to the schedule, never run on the stream.
    load: Duration,
    /// Number of analysed windows and their measured wall time, for evaluation.
    pub(super) runs: u64,
    pub(super) run_time: Duration,
    pub(super) max_run: Duration,
    priority: bool,
    params: Params,
}
impl Default for Emotion {
    fn default() -> Self {
        Self {
            classifier: None,
            baseline: Baseline::default(),
            rules: Rules::default(),
            tune: Tune::default(),
            window: VecDeque::new(),
            end: None,
            next: 0,
            last_run: None,
            period: 16000,
            last_speech: 0,
            speech_since_update: 0,
            budget: Budget::default(),
            cost: Cost::Simulated(Duration::from_millis(200)),
            load: Duration::ZERO,
            runs: 0,
            run_time: Duration::ZERO,
            max_run: Duration::ZERO,
            priority: false,
            params: Params::default(),
        }
    }
}
impl Emotion {
    pub fn new(model: Option<&Path>) -> (Self, Option<crate::wire::Fault>) {
        let mut result = Self {
            priority: budget::lower_priority(),
            cost: Cost::Measured,
            ..Self::default()
        };
        let fault = model.and_then(|path| {
            let start = Instant::now();
            let loaded = SenseVoice::load(path);
            result.load = start.elapsed();
            match loaded {
                Ok(model) => {
                    result.classifier = Some(Box::new(model));
                    None
                }
                Err(()) => Some(crate::wire::Fault::ModelBad),
            }
        });
        (result, fault)
    }
    /// Production constructor. Fast WAV replay uses the normal run cost (200 ms), so its
    /// cadence does not depend on the machine it runs on. Live runs measure their own cost.
    pub fn for_run(model: Option<&Path>, fast: bool) -> (Self, Option<crate::wire::Fault>) {
        let (e, fault) = Self::new(model);
        if fast {
            (e.simulated(NORMAL_COST), fault)
        } else {
            (e, fault)
        }
    }
    /// Replay with a fixed run cost, so the cadence is the same as on a machine of that speed.
    pub fn simulated(mut self, cost: Duration) -> Self {
        self.cost = Cost::Simulated(cost);
        // Model load time is machine-dependent, so a simulated clock does not count it.
        self.load = Duration::ZERO;
        self
    }
    fn schedule(&mut self, cost: Duration) -> u64 {
        self.period = ((5. * cost.as_secs_f64()).max(1.0f64) * 16000.).round() as u64;
        self.period
    }
    fn samples(window: &VecDeque<SpeechBlock>) -> (Vec<f32>, usize) {
        let skip = (window.len() * 256).saturating_sub(48000);
        let samples = window
            .iter()
            .flat_map(|b| b.block.samples)
            .skip(skip)
            .collect();
        let speech = window
            .iter()
            .enumerate()
            .map(|(i, b)| {
                if b.speech {
                    256 - if i == 0 { skip } else { 0 }
                } else {
                    0
                }
            })
            .sum();
        (samples, speech)
    }
    fn extract(&mut self, samples: &[f32]) -> (Option<[f32; 8]>, Option<f32>) {
        let prosody = features::prosody(samples);
        let tags = match self.classifier.as_mut() {
            Some(m) => match m.predict(samples) {
                Ok(tags) => Some(tags),
                Err(()) => return (None, None),
            },
            None => None,
        };
        // Laughter is meaningful even when unvoiced; missing pitch cannot become a z-score.
        let x = prosody.map(|p| {
            let mut x = [0.; 8];
            x[..3].copy_from_slice(&p);
            if let Some(tags) = tags {
                x[3..].copy_from_slice(&tags.log_emotion);
            }
            x
        });
        (x, tags.map(|t| t.laughter))
    }
}
impl Processor for Emotion {
    fn mode(&self) -> Mode {
        if self.classifier.is_some() {
            Mode::Model
        } else {
            Mode::Basic
        }
    }
    fn process(&mut self, block: &Block, speech: bool) -> Option<Output> {
        if !self.priority {
            self.priority = budget::lower_priority();
        }
        let params = self.params.for_mode(self.mode());
        let end = block.start + 256;
        if self.end.is_none() {
            // A model load delays the first analysis; it never stalls the stream.
            self.next = block.start + (5. * self.load.as_secs_f64() * 16000.) as u64;
        }
        if self.end.is_some_and(|last| last != block.start) {
            self.window.clear();
            self.rules = Rules::default();
            self.next = block.start + 16000;
            self.last_run = None;
            self.last_speech = block.start;
            self.speech_since_update = 0;
        }
        self.end = Some(end);
        if speech {
            self.last_speech = end;
            self.speech_since_update += 256;
        }
        self.window.push_back(SpeechBlock {
            block: block.clone(),
            speech,
        });
        while self.window.len() > 188 {
            self.window.pop_front();
        }
        let mut fresh = false;
        let mut laughter = None;
        if end >= self.next {
            let (samples, count) = Self::samples(&self.window);
            if count >= 19200 && self.priority {
                let started = Instant::now();
                let (x, laugh) = self.extract(&samples);
                let elapsed = started.elapsed();
                self.runs += 1;
                self.run_time += elapsed;
                self.max_run = self.max_run.max(elapsed);
                let cost = match self.cost {
                    Cost::Measured => elapsed,
                    Cost::Simulated(d) => d,
                };
                laughter = laugh;
                if let Some(x) = x {
                    let since = end - self.last_run.unwrap_or(end.saturating_sub(16000));
                    if let Some(z) = self.baseline.z(x, &params.floor, params.warmup) {
                        let p = [x[3], x[4], x[5], x[6], x[7]].map(f32::exp);
                        self.rules.update(z, p, since as f32 / 16000., &params);
                        fresh = true;
                    }
                    self.baseline
                        .observe(x, self.speech_since_update as f64 / 16000., &params);
                    self.speech_since_update = 0;
                } else {
                    self.rules.break_sequence();
                }
                self.last_run = Some(end);
                self.next = end + self.schedule(cost);
            } else {
                // Not enough speech to analyse: the stream goes on, and the next check is in 1 s.
                self.rules.break_sequence();
                self.next = end + 16000;
            }
        }
        Some(self.rules.tick(
            end,
            (end.saturating_sub(self.last_speech)) as f32 / 16000.,
            self.mode(),
            &self.tune,
            &params,
            fresh,
            laughter,
            self.period,
        ))
    }
    fn tune(&mut self, tune: &Tune) {
        if tune.valid() {
            self.tune = tune.clone();
            self.rules.retune();
        }
    }
    fn load_profile(&mut self, profile: Option<&ProfilePart>) {
        if profile.is_some_and(|p| !p.valid()) {
            return;
        }
        self.baseline = profile.map(Baseline::from_profile).unwrap_or_default();
        self.rules = Rules::default();
        self.speech_since_update = 0;
    }
    fn fit_baseline(&mut self, talk: &[SpeechBlock]) -> Option<ProfilePart> {
        let mut fit = Baseline::default();
        let mut window = VecDeque::new();
        let mut end = None;
        let mut next = 0;
        let mut speech_since_update = 0;
        for input in talk {
            if input.speech {
                speech_since_update += 256;
            }
            if end.is_some_and(|e| input.block.start != e) {
                window.clear();
                next = 0;
            }
            let at = input.block.start + 256;
            end = Some(at);
            window.push_back(input.clone());
            while window.len() > 188 {
                window.pop_front();
            }
            if next == 0 {
                next = input.block.start + 16000;
            }
            if at < next {
                continue;
            }
            next += 16000;
            let (samples, count) = Self::samples(&window);
            if count < 19200 {
                continue;
            }
            self.budget.wait();
            let start = Instant::now();
            if let (Some(x), _) = self.extract(&samples) {
                fit.push(x, speech_since_update as f64 / 16000.);
                speech_since_update = 0;
            }
            self.budget.charge(start);
        }
        fit.profile().filter(ProfilePart::valid)
    }
}

#[cfg(test)]
mod evaluation;
#[cfg(test)]
mod tests;
