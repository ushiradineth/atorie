use super::ProfilePart;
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
        // Same five-window confidence as a warmed-up speaker, with a finite prior.
        Self {
            mean: p.mean.map(f64::from),
            m2: p.sd.map(|s| f64::from(s).powi(2) * 5.),
            weight: 5.,
            count: 5,
        }
    }
    pub fn z(&self, x: [f32; 8], floors: &[f32; 8]) -> Option<[f32; 8]> {
        (self.count >= 5).then(|| {
            std::array::from_fn(|i| {
                ((x[i] as f64 - self.mean[i])
                    / (self.m2[i] / self.weight).sqrt().max(floors[i] as f64))
                    as f32
            })
        })
    }
    pub fn push(&mut self, x: [f32; 8], speech_seconds: f64) {
        let decay = 0.5_f64.powf(speech_seconds / 180.);
        self.weight *= decay;
        for (i, value) in x.into_iter().enumerate() {
            self.m2[i] *= decay;
            let delta = value as f64 - self.mean[i];
            self.mean[i] += delta / (self.weight + 1.);
            self.m2[i] += delta * (value as f64 - self.mean[i]);
        }
        self.weight += 1.;
        self.count += 1;
    }
    pub fn profile(&self) -> Option<ProfilePart> {
        (self.count > 0).then(|| ProfilePart {
            mean: self.mean.map(|x| x as f32),
            sd: self.m2.map(|x| (x / self.weight).sqrt() as f32),
        })
    }
}
