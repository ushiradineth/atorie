use super::{
    ProfilePart,
    rules::{self, Params},
};
use crate::wire::Mode;
/// Minimum sd for loud, pitch, high, H, S, A, N, U. Raised for H, S, A, U after the
/// neutral-reading change rate was measured: the wider floor keeps a calm speaker's
/// ordinary fluctuation from reading as a mood.
pub(super) const FLOORS: [f32; 8] = [1., 0.5, 0.5, 1., 1., 1., 0.5, 1.];

#[derive(Default)]
pub(super) struct Baseline {
    mean: [f64; 8],
    m2: [f64; 8],
    weight: f64,
    count: usize,
}
impl Baseline {
    pub fn from_profile(p: &ProfilePart) -> Self {
        // Preserve the saved profile's finite five-window prior.
        Self {
            mean: p.mean.map(f64::from),
            m2: p.sd.map(|s| f64::from(s).powi(2) * 5.),
            weight: 5.,
            count: 5,
        }
    }
    pub fn z(&self, x: [f32; 8], floors: &[f32; 8], windows: usize) -> Option<[f32; 8]> {
        (self.count >= windows).then(|| {
            std::array::from_fn(|i| {
                ((x[i] as f64 - self.mean[i])
                    / (self.m2[i] / self.weight).sqrt().max(floors[i] as f64))
                    as f32
            })
        })
    }
    /// Live learning. An expressive window weighs less, so a minute of excitement stays visible,
    /// but never zero, so no baseline is frozen for good.
    pub fn observe(&mut self, x: [f32; 8], speech_seconds: f64, params: &Params) {
        let mut weight = 1.;
        if params.calm_baseline
            && self.count >= params.learn_windows
            && let Some(z) = self.z(x, &params.floor, params.warmup)
        {
            let pr: [f32; 5] = std::array::from_fn(|i| x[3 + i].exp());
            let prosody = rules::scores(z, Mode::Basic).0 > params.calm_z;
            // H, S, A, U with the probability each must also exceed.
            let named = [(0, 0.04), (1, 0.1), (2, 0.03), (4, 0.04)]
                .into_iter()
                .any(|(i, p)| z[3 + i] > params.calm_z && pr[i] > p);
            if (prosody || named) && !rules::neutral_evidence(&pr, params) {
                weight = params.expressive_weight;
            }
        }
        self.push_weighted(x, speech_seconds, weight);
    }
    pub fn push(&mut self, x: [f32; 8], speech_seconds: f64) {
        self.push_weighted(x, speech_seconds, 1.);
    }
    fn push_weighted(&mut self, x: [f32; 8], speech_seconds: f64, weight: f64) {
        let decay = 0.5_f64.powf(speech_seconds / 180.);
        self.weight *= decay;
        for (i, value) in x.into_iter().enumerate() {
            self.m2[i] *= decay;
            let delta = value as f64 - self.mean[i];
            self.mean[i] += weight * delta / (self.weight + weight);
            self.m2[i] += weight * delta * (value as f64 - self.mean[i]);
        }
        self.weight += weight;
        self.count += 1;
    }
    pub fn profile(&self) -> Option<ProfilePart> {
        (self.count > 0).then(|| ProfilePart {
            mean: self.mean.map(|x| x as f32),
            sd: self.m2.map(|x| (x / self.weight).sqrt() as f32),
        })
    }
}
