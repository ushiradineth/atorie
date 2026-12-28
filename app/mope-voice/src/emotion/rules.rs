use super::{Output, baseline::FLOORS};
use crate::wire::{Allowed, Mode, Mood, Tune};

/// Decision parameters. `Default` is the shipped rule set; experiments vary them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Params {
    /// sd floors for loud, pitch, high, H, S, A, N, U (see `baseline::FLOORS`).
    pub floor: [f32; 8],
    /// Floors on the smoothed raw probability of H, S, A, N, U. Zero is off.
    pub p_min: [f32; 5],
    /// Consecutive windows basic hype needs.
    pub basic_run: u8,
    /// Model mode: seconds to stay neutral after a mood ends before a new one may start.
    /// Surprised may still interrupt. Zero is off.
    pub neutral_gap: f32,
    /// Model mode: minimum seconds a mood is held, if larger than the user's `voiceHold`. Zero is off.
    pub hold_floor: f32,
}
impl Default for Params {
    fn default() -> Self {
        Self {
            floor: FLOORS,
            p_min: [0.04, 0.1, 0.03, 0., 0.04],
            basic_run: 3,
            neutral_gap: 0.,
            hold_floor: 0.,
        }
    }
}

/// Two-window guards that hold for the current window.
#[derive(Clone, Copy, Debug)]
pub(super) struct Ready {
    pub angry: bool,
    pub sad: bool,
    pub surprise: bool,
    pub basic: bool,
}

pub(super) struct Rules {
    pub smooth: Option<[f32; 8]>,
    /// Smoothed raw probabilities of H, S, A, N, U.
    pub prob: Option<[f32; 5]>,
    pub output: Output,
    entered: u64,
    next_level: u64,
    angry: u8,
    sad: u8,
    basic: u8,
    laugh_until: Option<u64>,
    surprise_armed: bool,
    /// Audio time at which the last mood ended, for the neutral gap.
    left: Option<u64>,
}
impl Default for Rules {
    fn default() -> Self {
        Self {
            smooth: None,
            prob: None,
            output: Output::default(),
            entered: 0,
            next_level: 0,
            angry: 0,
            sad: 0,
            basic: 0,
            laugh_until: None,
            surprise_armed: true,
            left: None,
        }
    }
}
impl Rules {
    /// Folds in an analysed window. `seconds` is the audio time since the previous one, so the
    /// 1.5 s time constant holds whatever the cadence.
    pub fn update(&mut self, z: [f32; 8], p: [f32; 5], seconds: f32) {
        let alpha = 1. - (-seconds.max(0.) / 1.5).exp();
        let s = self.smooth.get_or_insert(z);
        for (s, z) in s.iter_mut().zip(z) {
            *s += alpha * (z - *s);
        }
        let q = self.prob.get_or_insert(p);
        for (q, p) in q.iter_mut().zip(p) {
            *q += alpha * (p - *q);
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        at: u64,
        silence: f32,
        mode: Mode,
        tune: &Tune,
        params: &Params,
        new_window: bool,
        laughter: Option<f32>,
        period: u64,
    ) -> Output {
        let previous_mood = self.output.mood;
        if mode == Mode::Model && tune.allow.contains(&Allowed::Laugh) {
            // Held until the next analysed window plus one second, since windows are sparse.
            if laughter.is_some_and(|p| p > 0.5) {
                self.laugh_until = Some(at + period + 16000);
            }
        } else {
            self.laugh_until = None;
        }
        self.output.laugh = self.laugh_until.is_some_and(|t| at < t);
        let z = self.smooth.unwrap_or([0.; 8]);
        let pr = self.prob.unwrap_or([0.; 5]);
        let (arousal, valence) = scores(z, mode);
        self.output.arousal = arousal;
        self.output.valence = valence;
        let s = tune.sense;
        if new_window {
            let ok = |m| passes(m, z, arousal, s, 1., mode, &pr, params);
            self.angry = if ok(Mood::Angry) {
                self.angry.saturating_add(1)
            } else {
                0
            };
            self.sad = if ok(Mood::Sad) {
                self.sad.saturating_add(1)
            } else {
                0
            };
            self.basic = if ok(Mood::Hype) {
                self.basic.saturating_add(1)
            } else {
                0
            };
            if z[7] <= 0.75 / s {
                self.surprise_armed = true;
            }
        }
        if self.smooth.is_none() || silence >= 10. || tune.mood == 0 {
            self.output.mood = Mood::Neutral;
            if silence >= 10. {
                self.smooth = None;
                self.prob = None;
                self.break_sequence();
            }
        } else {
            let ready = Ready {
                angry: self.angry >= 2,
                sad: self.sad >= 2,
                surprise: self.surprise_armed,
                basic: self.basic >= params.basic_run,
            };
            let current = self.output.mood;
            let expired_surprise =
                current == Mood::Surprised && at.saturating_sub(self.entered) >= 24000;
            let enabled = allowed(current, tune);
            let hold = if mode == Mode::Model {
                tune.hold.max(params.hold_floor)
            } else {
                tune.hold
            };
            let held = current != Mood::Neutral
                && at.saturating_sub(self.entered) < (hold * 16000.) as u64;
            let candidate = choose(z, &pr, mode, tune, ready, params);
            let interrupt = candidate == Mood::Surprised;
            let leave = !passes(current, z, arousal, s, 0.5, mode, &pr, params);
            let rival = candidate != Mood::Neutral
                && candidate != current
                && margin(candidate, z, arousal, s, mode)
                    > margin(current, z, arousal, s, mode) + 0.4;
            // Model mode: a new mood may not start until the neutral gap has passed.
            let resting = mode == Mode::Model
                && current == Mood::Neutral
                && candidate != Mood::Neutral
                && !interrupt
                && self
                    .left
                    .is_some_and(|t| at.saturating_sub(t) < (params.neutral_gap * 16000.) as u64);
            let next = if expired_surprise || !enabled || resting {
                Mood::Neutral
            } else if current == Mood::Neutral || interrupt || (!held && rival) {
                candidate
            } else if !held && leave {
                Mood::Neutral
            } else {
                current
            };
            if next != current {
                self.entered = at;
                if next == Mood::Surprised {
                    self.surprise_armed = false;
                }
                self.output.mood = next;
            }
        }
        if previous_mood != Mood::Neutral && self.output.mood == Mood::Neutral {
            self.left = Some(at);
        }
        let periodic = at >= self.next_level;
        if periodic {
            self.next_level = (at / 16000 + 1) * 16000;
        }
        if periodic || new_window || previous_mood != self.output.mood {
            self.output.level = intensity(self.output.mood, z, arousal, s, silence, mode);
        }
        self.output.clone()
    }
    pub fn retune(&mut self) {
        self.next_level = 0;
    }
    pub fn break_sequence(&mut self) {
        self.angry = 0;
        self.sad = 0;
        self.basic = 0;
    }
}
/// Threshold selection shared by streaming stability and isolated-clip evaluation.
pub(super) fn choose(
    z: [f32; 8],
    pr: &[f32; 5],
    mode: Mode,
    tune: &Tune,
    ready: Ready,
    params: &Params,
) -> Mood {
    let (arousal, _) = scores(z, mode);
    if mode == Mode::Basic {
        return if ready.basic
            && allowed(Mood::Hype, tune)
            && passes(Mood::Hype, z, arousal, tune.sense, 1., mode, pr, params)
        {
            Mood::Hype
        } else {
            Mood::Neutral
        };
    }
    let mut candidate = Mood::Neutral;
    let mut best = 0.;
    for (m, guard) in [
        (Mood::Happy, true),
        (Mood::Angry, ready.angry),
        (Mood::Sad, ready.sad),
        (Mood::Surprised, ready.surprise),
    ] {
        let enabled = allowed(m, tune)
            || (m == Mood::Happy && allowed(Mood::Hype, tune) && arousal > 0.8 / tune.sense);
        let margin = margin(m, z, arousal, tune.sense, mode);
        if guard
            && enabled
            && passes(m, z, arousal, tune.sense, 1., mode, pr, params)
            && margin > best
        {
            candidate = m;
            best = margin;
        }
    }
    if candidate == Mood::Happy && allowed(Mood::Hype, tune) && arousal > 0.8 / tune.sense {
        Mood::Hype
    } else {
        candidate
    }
}
pub(super) fn scores(z: [f32; 8], mode: Mode) -> (f32, f32) {
    let p = (0.5 * z[0] + z[1] + z[2]) / 2.5;
    if mode == Mode::Basic {
        (p, 0.)
    } else {
        (
            (p + (z[3].max(z[5]).max(z[7]) - z[4].max(z[6])) / 2.) / 2.,
            (z[3] - z[4].max(z[5])) / 2.,
        )
    }
}
fn allowed(m: Mood, tune: &Tune) -> bool {
    let a = match m {
        Mood::Neutral => return true,
        Mood::Happy => Allowed::Happy,
        Mood::Hype => Allowed::Hype,
        Mood::Angry => Allowed::Angry,
        Mood::Sad => Allowed::Sad,
        Mood::Surprised => Allowed::Surprised,
    };
    tune.allow.contains(&a)
}
/// Absolute plausibility: the smoothed raw probability of the emotion, in model mode only.
fn plausible(m: Mood, pr: &[f32; 5], k: f32, mode: Mode, params: &Params) -> bool {
    if mode == Mode::Basic {
        return true;
    }
    let i = match m {
        Mood::Neutral => return true,
        Mood::Happy | Mood::Hype => 0,
        Mood::Sad => 1,
        Mood::Angry => 2,
        Mood::Surprised => 4,
    };
    pr[i] >= params.p_min[i] * k
}
#[allow(clippy::too_many_arguments)]
fn passes(
    m: Mood,
    z: [f32; 8],
    a: f32,
    s: f32,
    k: f32,
    mode: Mode,
    pr: &[f32; 5],
    params: &Params,
) -> bool {
    let relative = match m {
        Mood::Neutral => false,
        Mood::Happy => z[3] > k / s,
        Mood::Hype if mode == Mode::Basic => a > k / s,
        Mood::Hype => z[3] > k / s && a > 0.8 * k / s,
        Mood::Angry => z[5] > 1.2 * k / s && a > 0.5 * k / s,
        Mood::Sad => z[4] > 1.5 * k / s && a < -0.5 * k / s,
        Mood::Surprised => z[7] > 1.5 * k / s,
    };
    relative && plausible(m, pr, k, mode, params)
}
fn margin(m: Mood, z: [f32; 8], a: f32, s: f32, mode: Mode) -> f32 {
    match m {
        Mood::Neutral => 0.,
        Mood::Happy => z[3] - 1. / s,
        Mood::Hype if mode == Mode::Basic => a - 1. / s,
        Mood::Hype => a - 0.8 / s,
        Mood::Angry => z[5] - 1.2 / s,
        Mood::Sad => z[4] - 1.5 / s,
        Mood::Surprised => z[7] - 1.5 / s,
    }
}
pub(super) fn intensity(m: Mood, z: [f32; 8], a: f32, s: f32, silence: f32, mode: Mode) -> f32 {
    let part = |x: f32, e: f32| ((x - e / s / 2.) / (e / s)).clamp(0., 1.);
    let fade = if silence >= 10. {
        0.
    } else if silence <= 3. {
        1.
    } else {
        (-(silence - 3.) / 4.).exp()
    };
    let level = match m {
        Mood::Neutral => 0.,
        Mood::Happy => part(z[3], 1.),
        Mood::Hype if mode == Mode::Basic => part(a, 1.),
        Mood::Hype => part(z[3], 1.).min(part(a, 0.8)),
        Mood::Angry => part(z[5], 1.2),
        Mood::Sad => part(z[4], 1.5),
        Mood::Surprised => part(z[7], 1.5),
    };
    level * fade
}
