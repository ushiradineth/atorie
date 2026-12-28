//! Kaldi-compatible fbank and SenseVoice LFR frontend. No text or vocabulary data.
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex, num_complex::Complex};
use std::sync::{Arc, OnceLock};

pub(super) struct Frontend {
    fft: Arc<dyn RealToComplex<f32>>,
    weights: Vec<Vec<(usize, f32)>>,
    window: Vec<f32>,
}
impl Default for Frontend {
    fn default() -> Self {
        let mel = |hz: f32| 1127. * (1. + hz / 700.).ln();
        let low = mel(20.);
        let step = (mel(8000.) - low) / 81.;
        let weights = (0..80)
            .map(|b| {
                let left = low + b as f32 * step;
                (0..256)
                    .filter_map(|i| {
                        let m = mel(i as f32 * 16000. / 512.);
                        let w = ((m - left) / step).min((left + 2. * step - m) / step);
                        (w > 0.).then_some((i, w))
                    })
                    .collect()
            })
            .collect();
        Self {
            fft: RealFftPlanner::new().plan_fft_forward(512),
            weights,
            window: (0..400)
                .map(|i| 0.54 - 0.46 * (2. * std::f32::consts::PI * i as f32 / 399.).cos())
                .collect(),
        }
    }
}
impl Frontend {
    pub fn extract(&self, samples: &[f32], neg_mean: &[f32; 560], inv_sd: &[f32; 560]) -> Vec<f32> {
        if samples.is_empty() {
            return Vec::new();
        }
        // snip_edges=false: centred frames, reflected samples at both ends.
        let frames = (samples.len() + 80) / 160;
        let mut banks = Vec::with_capacity(frames);
        let mut input = self.fft.make_input_vec();
        let mut output = self.fft.make_output_vec();
        let mut scratch = self.fft.make_scratch_vec();
        for frame in 0..frames {
            for (i, x) in input[..400].iter_mut().enumerate() {
                let mut at = (frame * 160 + i) as isize - 120;
                while at < 0 || at >= samples.len() as isize {
                    at = if at < 0 {
                        -at - 1
                    } else {
                        2 * samples.len() as isize - at - 1
                    };
                }
                *x = samples[at as usize] * 32768.;
            }
            let mean = input[..400].iter().sum::<f32>() / 400.;
            input[..400].iter_mut().for_each(|x| *x -= mean);
            for i in (1..400).rev() {
                input[i] -= 0.97 * input[i - 1];
            }
            input[0] *= 0.03;
            for (x, w) in input[..400].iter_mut().zip(&self.window) {
                *x *= w;
            }
            input[400..].fill(0.);
            self.fft
                .process_with_scratch(&mut input, &mut output, &mut scratch)
                .expect("fixed FFT sizes");
            let mut bank = [0.; 80];
            for (b, weights) in bank.iter_mut().zip(&self.weights) {
                *b = weights
                    .iter()
                    .map(|(i, w)| output[*i].norm_sqr() * w)
                    .sum::<f32>()
                    .max(f32::EPSILON)
                    .ln();
            }
            banks.push(bank);
        }
        let mut result = Vec::with_capacity(frames.div_ceil(6) * 560);
        for f in 0..frames.div_ceil(6) {
            for j in 0..7 {
                let at = (f * 6 + j).saturating_sub(3).min(frames - 1);
                for (b, value) in banks[at].iter().enumerate() {
                    let k = j * 80 + b;
                    result.push((value + neg_mean[k]) * inv_sd[k]);
                }
            }
        }
        result
    }
}

pub(super) fn percentile(values: &mut [f32], p: f32) -> f32 {
    values.sort_unstable_by(f32::total_cmp);
    let at = (values.len() - 1) as f32 * p;
    let lo = at.floor() as usize;
    let hi = at.ceil() as usize;
    values[lo] + (values[hi] - values[lo]) * (at - lo as f32)
}

/// Forward and inverse FFT plans for 1024 points, built once.
type Plans = (Arc<dyn RealToComplex<f32>>, Arc<dyn ComplexToReal<f32>>);

/// 40 ms normalised autocorrelation, 10 ms hops. Missing pitch stays missing.
/// Autocorrelation for all lags comes from one FFT per frame, which is the same sums as the
/// direct form: zero padding to 1024 keeps every lag up to 228 free of wrap-around.
pub(super) fn prosody(samples: &[f32]) -> Option<[f32; 3]> {
    #[cfg(test)]
    if let Some(result) =
        super::evaluation::cached_numbers("prosody-", samples, || Ok(prosody_uncached(samples)))
    {
        return result.expect("pure numeric feature extraction");
    }
    prosody_uncached(samples)
}
fn prosody_uncached(samples: &[f32]) -> Option<[f32; 3]> {
    static PLAN: OnceLock<Plans> = OnceLock::new();
    let (fwd, inv) = PLAN.get_or_init(|| {
        let mut planner = RealFftPlanner::<f32>::new();
        (
            planner.plan_fft_forward(1024),
            planner.plan_fft_inverse(1024),
        )
    });
    let mut frames = Vec::new();
    let mut input = fwd.make_input_vec();
    let mut spectrum = fwd.make_output_vec();
    let mut power = inv.make_input_vec();
    let mut corr = inv.make_output_vec();
    let mut scratch = fwd.make_scratch_vec();
    let mut inv_scratch = inv.make_scratch_vec();
    for raw in samples.windows(640).step_by(160) {
        let mean = raw.iter().sum::<f32>() / 640.;
        let x: Vec<f32> = raw.iter().map(|v| v - mean).collect();
        let energy = x.iter().map(|x| x * x).sum::<f32>() / 640.;
        if energy < 1e-12 {
            continue;
        }
        input[..640].copy_from_slice(&x);
        input[640..].fill(0.);
        fwd.process_with_scratch(&mut input, &mut spectrum, &mut scratch)
            .expect("fixed FFT sizes");
        for (p, c) in power.iter_mut().zip(&spectrum) {
            *p = Complex::new(c.norm_sqr(), 0.);
        }
        inv.process_with_scratch(&mut power, &mut corr, &mut inv_scratch)
            .expect("fixed FFT sizes");
        // prefix[k] = sum of x[0..k]^2
        let mut prefix = [0f32; 641];
        for (i, v) in x.iter().enumerate() {
            prefix[i + 1] = prefix[i] + v * v;
        }
        let total = prefix[640];
        let mut best = (0., 40);
        for lag in 40..=228 {
            let xy = corr[lag] / 1024.;
            let xx = total - prefix[lag];
            let yy = prefix[640 - lag];
            let r = xy / (xx * yy).sqrt().max(1e-20);
            if r > best.0 + 1e-6 {
                best = (r, lag);
            }
        }
        frames.push((
            10. * energy.log10(),
            12. * (16000. / best.1 as f32 / 100.).log2(),
            best.0,
        ));
    }
    if frames.is_empty() {
        return None;
    }
    let mut levels: Vec<_> = frames.iter().map(|x| x.0).collect();
    let floor = percentile(&mut levels, 0.9) - 25.;
    let mut pitch: Vec<_> = frames
        .iter()
        .filter(|x| x.2 > 0.5 && x.0 >= floor)
        .map(|x| x.1)
        .collect();
    if pitch.is_empty() {
        return None;
    }
    Some([
        levels.iter().sum::<f32>() / levels.len() as f32,
        percentile(&mut pitch, 0.5),
        percentile(&mut pitch, 0.9),
    ])
}
