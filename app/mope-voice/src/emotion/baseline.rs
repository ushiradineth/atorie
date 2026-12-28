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
    pub fn observe(&mut self, x: [f32; 8], seconds: f64, params: &super::rules::Params) {
        if params.calm_baseline
            && let Some(z) = self.z(x, &params.floor, params.warmup)
        {
            // Excluding expressive variance matters as much as excluding its mean.
            // Learning keeps the original probability floors as mood decisions loosen.
            let expressive = [3, 4, 5, 7]
                .into_iter()
                .any(|i| z[i] > params.calm_z && x[i].exp() > [0.04, 0.1, 0.03, 0., 0.04][i - 3]);
            let excited = super::rules::scores(z, crate::wire::Mode::Basic).0 > params.calm_z;
            if expressive || excited {
                return;
            }
        }
        self.push(x, seconds);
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
