//! T4 owns this directory. All methods, including model load and baseline fitting,
//! execute on the emotion worker, never on the mouth thread. Decode no model text.
use crate::{
    audio::Block,
    wire::{Mode, Mood, Tune, range},
};
use serde::{Deserialize, Serialize};
use std::path::Path;
#[cfg(windows)]
use windows as _;
use {rten as _, rten_tensor as _};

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
/// T1 stub: basic neutral, no inference. T4 loads an optional model here, falling back
/// to basic with model_bad for an unreadable/corrupt file; missing optional pack is basic.
#[derive(Default)]
pub struct Emotion;
impl Emotion {
    pub fn new(model: Option<&Path>) -> (Self, Option<crate::wire::Fault>) {
        (Self, model.map(|_| crate::wire::Fault::ModelBad))
    }
}
impl Processor for Emotion {
    fn mode(&self) -> Mode {
        Mode::Basic
    }
    fn process(&mut self, _: &Block, _: bool) -> Option<Output> {
        None
    }
    fn tune(&mut self, _: &Tune) {}
    fn load_profile(&mut self, _: Option<&ProfilePart>) {}
    fn fit_baseline(&mut self, talk: &[SpeechBlock]) -> Option<ProfilePart> {
        (!talk.is_empty()).then(ProfilePart::default)
    }
}
