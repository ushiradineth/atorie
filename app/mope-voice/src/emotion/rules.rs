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
    /// Time constant of the z-score and probability smoothing.
    pub smooth_seconds: f32,
    /// Consecutive windows anger and sadness need in model mode.
    pub model_run: u8,
    /// Earlier usable windows needed before the first decision.
    pub warmup: usize,
    /// Whether expressive windows teach the baseline less than ordinary ones.
    pub calm_baseline: bool,
    /// Baseline sds above which a window counts as expressive.
    pub calm_z: f32,
    /// Observations, including a saved profile's, learnt at full weight whatever they sound like.
    pub learn_windows: usize,
    /// Observation weight of an expressive window after that. Ordinary windows weigh 1.
    pub expressive_weight: f64,
    /// Floor on N above which, as the strongest answer, the mood is neutral. None is off.
    pub neutral_min: Option<f32>,
    /// Floors on H and A above which, as the strongest answer, the baseline score is not needed.
    pub absolute_min: Option<[f32; 2]>,
    /// Let strong happy evidence and rising prosody bypass neutral cancellation and rival holds.
    pub happy_rescue: bool,
}
impl Default for Params {
    fn default() -> Self {
        Self {
            floor: FLOORS,
            p_min: [0.02, 0.05, 0.015, 0., 0.02],
            basic_run: 3,
            smooth_seconds: 0.5,
            model_run: 1,
            warmup: 2,
            calm_baseline: true,
            calm_z: 1.5,
            learn_windows: 10,
            expressive_weight: 0.1,
            neutral_min: Some(0.1),
            absolute_min: Some([0.06, 0.08]),
            happy_rescue: true,
        }
    }
}

impl Params {
    pub fn for_mode(self, mode: Mode) -> Self {
        if mode == Mode::Basic {
            Self {
                warmup: 5,
                smooth_seconds: 1.5,
                calm_baseline: false,
                ..self
            }
        } else {
            self
        }
    }
}

/// Consecutive-window and surprise readiness for the current window.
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
        }
    }
}
impl Rules {
    /// Folds in an analysed window. `seconds` is the audio time since the previous one, so the
    /// configured time constant holds whatever the cadence.
    pub fn update(&mut self, z: [f32; 8], p: [f32; 5], seconds: f32, params: &Params) {
        let alpha = 1. - (-seconds.max(0.) / params.smooth_seconds).exp();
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
        // Neutral evidence, like silence, ends a mood even during its hold.
        if self.smooth.is_none()
            || silence >= 10.
            || tune.mood == 0
            || (mode == Mode::Model
                && neutral_evidence(&pr, params)
                && !happy_evidence(z, &pr, tune, params))
        {
            self.output.mood = Mood::Neutral;
            if silence >= 10. {
                self.smooth = None;
                self.prob = None;
                self.break_sequence();
            }
        } else {
            let ready = Ready {
                angry: self.angry >= params.model_run,
                sad: self.sad >= params.model_run,
                surprise: self.surprise_armed,
                basic: self.basic >= params.basic_run,
            };
            let current = self.output.mood;
            let expired_surprise =
                current == Mood::Surprised && at.saturating_sub(self.entered) >= 24000;
            let enabled = allowed(current, tune);
            let held = current != Mood::Neutral
                && at.saturating_sub(self.entered) < (tune.hold * 16000.) as u64;
            let candidate = choose(z, &pr, mode, tune, ready, params);
            let interrupt = candidate == Mood::Surprised
                || (mode == Mode::Model && happy_evidence(z, &pr, tune, params));
            let leave = !passes(current, z, arousal, s, 0.5, mode, &pr, params);
            let rival = candidate != Mood::Neutral
                && candidate != current
                && margin(candidate, z, arousal, s, mode, &pr, params)
                    > margin(current, z, arousal, s, mode, &pr, params) + 0.4;
            let next = if expired_surprise || !enabled {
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
        let periodic = at >= self.next_level;
        if periodic {
            self.next_level = (at / 16000 + 1) * 16000;
        }
        if periodic || new_window || previous_mood != self.output.mood {
            self.output.level = intensity(self.output.mood, z, arousal, s, silence, mode);
            // A dominant answer can name a mood the baseline score barely moved for. Show it too.
            if mode == Mode::Model
                && let Some(ratio) = dominance(self.output.mood, &pr, params)
            {
                let mut shown = (ratio - 0.5).clamp(0., 1.);
                if self.output.mood == Mood::Hype {
                    shown = shown.min(part(arousal, 0.8, s));
                }
                self.output.level = self.output.level.max(shown * fade(silence));
            }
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
    if happy_evidence(z, pr, tune, params) {
        return if allowed(Mood::Hype, tune) {
            Mood::Hype
        } else {
            Mood::Happy
        };
    }
    if neutral_evidence(pr, params) {
        return Mood::Neutral;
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
        let margin = margin(m, z, arousal, tune.sense, mode, pr, params);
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
/// Whether H, S, A, N or U at `i` is above each of the other four.
fn strongest(pr: &[f32; 5], i: usize) -> bool {
    pr.iter().enumerate().all(|(j, p)| j == i || *p < pr[i])
}
fn happy_evidence(z: [f32; 8], pr: &[f32; 5], tune: &Tune, params: &Params) -> bool {
    params.happy_rescue
        && (allowed(Mood::Happy, tune) || allowed(Mood::Hype, tune))
        && z[3] > 2. / tune.sense
        && scores(z, Mode::Basic).0 > 1.5 / tune.sense
        && scores(z, Mode::Model).0 > 0.8 / tune.sense
        && pr[0] >= params.p_min[0]
        && [1, 2, 4].into_iter().all(|i| pr[i] < pr[0])
}
pub(super) fn neutral_evidence(pr: &[f32; 5], params: &Params) -> bool {
    params
        .neutral_min
        .is_some_and(|floor| pr[3] >= floor && strongest(pr, 3))
}
/// Happy or angry probability over its absolute floor, when it is the model's strongest answer.
/// Sensitivity does not move this floor.
fn dominance(m: Mood, pr: &[f32; 5], params: &Params) -> Option<f32> {
    let [happy, angry] = params.absolute_min?;
    let (i, floor) = match m {
        Mood::Happy | Mood::Hype => (0, happy),
        Mood::Angry => (2, angry),
        _ => return None,
    };
    strongest(pr, i).then(|| pr[i] / floor)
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
    let dominant = dominance(m, pr, params).is_some_and(|ratio| ratio > k);
    let relative = match m {
        Mood::Neutral => false,
        Mood::Happy => z[3] > k / s || dominant,
        Mood::Hype if mode == Mode::Basic => a > k / s,
        Mood::Hype => (z[3] > k / s || dominant) && a > 0.8 * k / s,
        Mood::Angry => (z[5] > 1.2 * k / s || dominant) && a > 0.5 * k / s,
        Mood::Sad => z[4] > 1.5 * k / s && a < -0.5 * k / s,
        Mood::Surprised => z[7] > 1.5 * k / s,
    };
    relative && plausible(m, pr, k, mode, params)
}
fn margin(m: Mood, z: [f32; 8], a: f32, s: f32, mode: Mode, pr: &[f32; 5], params: &Params) -> f32 {
    let relative = match m {
        Mood::Neutral => 0.,
        Mood::Happy => z[3] - 1. / s,
        Mood::Hype if mode == Mode::Basic => a - 1. / s,
        Mood::Hype => a - 0.8 / s,
        Mood::Angry => z[5] - 1.2 / s,
        Mood::Sad => z[4] - 1.5 / s,
        Mood::Surprised => z[7] - 1.5 / s,
    };
    match dominance(m, pr, params) {
        Some(ratio) if mode == Mode::Model => relative.max(ratio.ln()),
        _ => relative,
    }
}
/// Level of one score against its threshold `e`: 0 at half of it, 1 at one and a half.
fn part(x: f32, e: f32, s: f32) -> f32 {
    ((x - e / s / 2.) / (e / s)).clamp(0., 1.)
}
pub(super) fn intensity(m: Mood, z: [f32; 8], a: f32, s: f32, silence: f32, mode: Mode) -> f32 {
    let level = match m {
        Mood::Neutral => 0.,
        Mood::Happy => part(z[3], 1., s),
        Mood::Hype if mode == Mode::Basic => part(a, 1., s),
        Mood::Hype => part(z[3], 1., s).min(part(a, 0.8, s)),
        Mood::Angry => part(z[5], 1.2, s),
        Mood::Sad => part(z[4], 1.5, s),
        Mood::Surprised => part(z[7], 1.5, s),
    };
    level * fade(silence)
}
fn fade(silence: f32) -> f32 {
    if silence >= 10. {
        0.
    } else if silence <= 3. {
        1.
    } else {
        (-(silence - 3.) / 4.).exp()
    }
}
