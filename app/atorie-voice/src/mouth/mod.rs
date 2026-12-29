//! T3 owns this directory. Processing and calibration stay on the engine thread.
use crate::{
    audio::Block,
    wire::{Tune, range},
};
use serde::{Deserialize, Serialize};
mod gate;
mod mfcc;
mod silero;

use gate::{Gate, Levels};
use mfcc::{Mfcc, level};
use silero::Silero;
use std::sync::OnceLock;

#[cfg(test)]
mod evaluation;

pub type Template = [f32; 12];
/// Saved numeric-only part. Templates are already blended half generic, half personal.
/// sd is the shared MFCC scale, never zero; noise/lo/hi are dBFS.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfilePart {
    pub noise: f32,
    pub lo: f32,
    pub hi: f32,
    pub vowels: [Template; 5],
    pub sd: Template,
}
impl Default for ProfilePart {
    fn default() -> Self {
        // A default profile must already survive the protocol's two-decimal save/load.
        let round = |x: f32| (x * 100.).round() / 100.;
        Self {
            noise: -70.,
            lo: -42.,
            hi: -20.,
            vowels: generic().vowels.map(|v| v.map(round)),
            sd: generic().sd.map(round),
        }
    }
}
impl ProfilePart {
    pub fn valid(&self) -> bool {
        range(self.noise, -90., 0.)
            && range(self.lo, -90., 0.)
            && range(self.hi, -90., 0.)
            // A fractional 12 dB interval can round down by a few f32 ulps.
            && self.hi - self.lo >= 12. - 0.00001
            && self
                .vowels
                .iter()
                .flatten()
                .all(|x| range(*x, -10000., 10000.))
            && self.sd.iter().all(|x| range(*x, 0.000001, 10000.))
    }
}
/// All levels are dBFS, `speech` is the held/provisional gate, `confirmed` means
/// Silero > 0.3 and level > tune.gate. Emotion and calibration receive confirmed speech.
#[derive(Clone, Debug)]
pub struct Output {
    pub open: f32,
    pub v: [f32; 5],
    pub db: f32,
    pub noise: f32,
    pub speech: bool,
    pub confirmed: bool,
}
/// Stable engine seam, also used by fake-module tests. No I/O in these methods.
pub trait Processor: Send {
    fn process(&mut self, block: &Block) -> Output;
    fn tune(&mut self, tune: &Tune);
    fn load_profile(&mut self, profile: Option<&ProfilePart>);
    /// Fit quiet noise and talk lo/hi; None means insufficient/invalid signal.
    fn fit_range(&self, quiet: &[Block], talk: &[Block]) -> Option<ProfilePart>;
    /// Fit one shape (0..5 = aa, ih, ou, ee, oh), returning the blended template.
    fn fit_vowel(&self, shape: usize, blocks: &[Block]) -> Option<Template>;
}
#[derive(Clone, Deserialize)]
struct Templates {
    vowels: [Template; 5],
    closed: [Template; 3],
    sd: Template,
}

fn generic() -> &'static Templates {
    static TEMPLATES: OnceLock<Templates> = OnceLock::new();
    TEMPLATES.get_or_init(|| {
        serde_json::from_str(include_str!("../../assets/vowels.json"))
            .expect("validated embedded vowel templates")
    })
}

pub struct Mouth {
    tune: Tune,
    profile: ProfilePart,
    levels: Levels,
    mfcc: Mfcc,
    earshot: earshot::Detector,
    silero: Silero,
    gate: Gate,
    window: [f32; 512],
    next: Option<u64>,
    open: f32,
    v: [f32; 5],
    closed: [Template; 3],
}

impl Default for Mouth {
    fn default() -> Self {
        Self {
            tune: Tune::default(),
            profile: ProfilePart::default(),
            levels: Levels::new(-42., -20.),
            mfcc: Mfcc::default(),
            earshot: earshot::Detector::default(),
            silero: Silero::default(),
            gate: Gate::default(),
            window: [0.; 512],
            next: None,
            open: 0.,
            v: [0.2; 5],
            closed: generic().closed,
        }
    }
}

impl Mouth {
    fn reset_stream(&mut self) {
        self.window.fill(0.);
        self.earshot = earshot::Detector::default();
        self.silero = Silero::default();
        self.gate = Gate::default();
        self.open = 0.;
        self.v = [0.2; 5];
    }

    fn distance(&self, x: &Template, mean: &Template) -> f32 {
        x.iter()
            .zip(mean)
            .zip(self.profile.sd)
            .map(|((x, m), sd)| ((x - m) / sd).powi(2))
            .sum()
    }

    fn shape(&mut self, x: &Template) -> bool {
        let distances = self.profile.vowels.map(|m| self.distance(x, &m));
        let nearest = distances.iter().copied().fold(f32::INFINITY, f32::min);
        // Subtracting the minimum preserves the softmax and avoids underflow.
        let weights = distances.map(|d| (-(d - nearest) / 2.).exp());
        let total = weights.iter().sum::<f32>();
        for (v, weight) in self.v.iter_mut().zip(weights) {
            *v += (1. - (-16_f32 / 40.).exp()) * (weight / total - *v);
        }
        self.closed.iter().any(|m| self.distance(x, m) < nearest)
    }
}

impl Processor for Mouth {
    fn process(&mut self, block: &Block) -> Output {
        if self.next.is_some_and(|next| next != block.start) {
            self.reset_stream();
        }
        self.next = Some(block.start + 256);
        self.window.copy_within(256.., 0);
        self.window[256..].copy_from_slice(&block.samples);
        let db = level(&self.window);
        let earshot = self.earshot.predict(block.samples.as_slice()).as_f32();
        let silero = self.silero.update(&block.samples);
        let (speech, confirmed) = self.gate.update(earshot, silero, db > self.tune.gate);
        if confirmed {
            self.levels.update(db);
        }
        let features = self.mfcc.extract(&self.window);
        let closed = self.shape(&features);
        let target = if speech && !closed {
            ((db - self.levels.lo) / (self.levels.hi - self.levels.lo)).clamp(0., 1.)
        } else {
            0.
        };
        let tau = if target > self.open { 20. } else { 35. };
        self.open += (1. - (-16_f32 / tau).exp()) * (target - self.open);
        Output {
            open: (self.open * self.tune.mouth).clamp(0., 1.),
            v: self.v,
            db,
            noise: self.profile.noise,
            speech,
            confirmed,
        }
    }

    fn tune(&mut self, tune: &Tune) {
        self.tune = tune.clone();
    }

    fn load_profile(&mut self, profile: Option<&ProfilePart>) {
        self.profile = profile.cloned().unwrap_or_default();
        self.levels = Levels::new(self.profile.lo, self.profile.hi);
    }

    fn fit_range(&self, quiet: &[Block], talk: &[Block]) -> Option<ProfilePart> {
        let levels = |blocks: &[Block]| {
            let mut window = [0.; 512];
            let mut previous = None;
            let mut values = Vec::new();
            for b in blocks {
                if previous == Some(b.start) {
                    window.copy_within(256.., 0);
                    window[256..].copy_from_slice(&b.samples);
                    values.push(level(&window));
                } else {
                    window[256..].copy_from_slice(&b.samples);
                }
                previous = Some(b.start + 256);
            }
            values.sort_by(f32::total_cmp);
            values
        };
        let quiet = levels(quiet);
        let talk = levels(talk);
        if quiet.len() < 2 || talk.len() < 2 {
            return None;
        }
        let percentile = |v: &[f32], p: f32| v[((v.len() - 1) as f32 * p).round() as usize];
        let hi = percentile(&talk, 0.90);
        let lo = percentile(&talk, 0.15).min(hi - 12.);
        let result = ProfilePart {
            noise: percentile(&quiet, 0.90),
            lo,
            hi,
            ..ProfilePart::default()
        };
        (result.valid() && hi > result.noise + 6.).then_some(result)
    }

    fn fit_vowel(&self, shape: usize, blocks: &[Block]) -> Option<Template> {
        let generic = generic().vowels.get(shape)?;
        let mut extractor = Mfcc::default();
        let mut window = [0.; 512];
        let mut previous = None;
        let mut sum = [0.; 12];
        let mut count = 0;
        for block in blocks {
            if previous == Some(block.start) {
                window.copy_within(256.., 0);
                window[256..].copy_from_slice(&block.samples);
                if level(&window) > self.tune.gate {
                    let features = extractor.extract(&window);
                    for (sum, x) in sum.iter_mut().zip(features) {
                        *sum += x;
                    }
                    count += 1;
                }
            } else {
                window[256..].copy_from_slice(&block.samples);
            }
            previous = Some(block.start + 256);
        }
        (count >= 5).then(|| std::array::from_fn(|i| (generic[i] + sum[i] / count as f32) * 0.5))
    }
}
