#[derive(Default)]
pub(super) struct Gate {
    provisional: f32,
    hold: u8,
}

impl Gate {
    pub(super) fn update(&mut self, earshot: f32, silero: f32, loud: bool) -> (bool, bool) {
        let confirmed = silero > 0.3 && loud;
        let yes = if silero > 0.3 {
            self.provisional = 0.;
            true
        } else if earshot > 0.9 && (self.provisional < 3. || silero > 0.1) {
            self.provisional += 1.;
            true
        } else {
            // Rearm gradually after the unconfirmed episode, not on every dip.
            if earshot < 0.54 {
                self.provisional = (self.provisional - 0.1).max(0.);
            }
            false
        };
        let speech = loud && (yes || self.hold > 0);
        if yes && loud {
            self.hold = 5;
        } else {
            self.hold = self.hold.saturating_sub(1);
        }
        (speech, confirmed)
    }
}

pub(super) struct Levels {
    bins: [f32; 91],
    pub(super) lo: f32,
    pub(super) hi: f32,
}

impl Levels {
    pub(super) fn new(lo: f32, hi: f32) -> Self {
        let w = (hi - lo) / 0.75;
        let a = lo - 0.15 * w;
        let mut bins = std::array::from_fn(|i| {
            let db = i as f32 - 90.;
            if db >= a && db <= a + w { 1. } else { 0. }
        });
        let total = bins.iter().sum::<f32>();
        for value in &mut bins {
            *value *= 62. / total;
        }
        Self { bins, lo, hi }
    }

    pub(super) fn update(&mut self, db: f32) {
        let fade = 0.5_f32.powf(1. / 1875.);
        for value in &mut self.bins {
            *value *= fade;
        }
        self.bins[(db.round() as i32 + 90).clamp(0, 90) as usize] += 1.;
        let total = self.bins.iter().sum::<f32>();
        let percentile = |fraction| {
            let mut sum = 0.;
            for (i, value) in self.bins.iter().enumerate() {
                sum += value;
                if sum >= total * fraction {
                    return i as f32 - 90.;
                }
            }
            0.
        };
        self.hi = percentile(0.90);
        self.lo = percentile(0.15).min(self.hi - 12.);
    }
}
