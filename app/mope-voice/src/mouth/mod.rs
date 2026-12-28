//! T3 owns this directory. Processing and calibration stay on the engine thread.
use crate::{
    audio::Block,
    wire::{Tune, range},
};
use serde::{Deserialize, Serialize};
use {earshot as _, realfft as _};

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
        Self {
            noise: -70.,
            lo: -42.,
            hi: -20.,
            vowels: [[0.; 12]; 5],
            sd: [1.; 12],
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
/// Silero > .3 and level > tune.gate. Emotion and calibration receive confirmed speech.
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
/// T1 deterministic stub: reports RMS and a simple level gate, with generic weights.
/// This is a wiring aid, not the speech detector or vowel classifier promised by T3.
#[derive(Default)]
pub struct Mouth {
    tune: Tune,
    profile: ProfilePart,
}
impl Processor for Mouth {
    fn process(&mut self, block: &Block) -> Output {
        let rms = (block.samples.iter().map(|x| x * x).sum::<f32>() / 256.).sqrt();
        let db = (20. * rms.max(0.00003162278).log10()).clamp(-90., 0.);
        let speech = db > self.tune.gate;
        Output {
            open: if speech {
                ((db - self.profile.lo) / (self.profile.hi - self.profile.lo) * self.tune.mouth)
                    .clamp(0., 1.)
            } else {
                0.
            },
            v: [1., 0., 0., 0., 0.],
            db,
            noise: self.profile.noise,
            speech,
            confirmed: speech,
        }
    }
    fn tune(&mut self, tune: &Tune) {
        self.tune = tune.clone();
    }
    fn load_profile(&mut self, profile: Option<&ProfilePart>) {
        self.profile = profile.cloned().unwrap_or_default();
    }
    fn fit_range(&self, quiet: &[Block], talk: &[Block]) -> Option<ProfilePart> {
        (!quiet.is_empty() && !talk.is_empty()).then(ProfilePart::default)
    }
    fn fit_vowel(&self, shape: usize, blocks: &[Block]) -> Option<Template> {
        (shape < 5 && !blocks.is_empty()).then_some([0.; 12])
    }
}
