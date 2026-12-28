use super::Template;
use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex32};
use std::{f32::consts::PI, sync::Arc};

pub(super) struct Mfcc {
    fft: Arc<dyn RealToComplex<f32>>,
    input: Vec<f32>,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    window: [f32; 512],
    filters: [[f32; 257]; 26],
    dct: [[f32; 26]; 12],
}

impl Default for Mfcc {
    fn default() -> Self {
        let fft = RealFftPlanner::new().plan_fft_forward(512);
        let mel = |f: f32| 2595. * (1. + f / 700.).log10();
        let bins: [usize; 28] = std::array::from_fn(|i| {
            let m = mel(80.) + (mel(7600.) - mel(80.)) * i as f32 / 27.;
            (513. * 700. * (10_f32.powf(m / 2595.) - 1.) / 16000.).floor() as usize
        });
        let mut filters = [[0.; 257]; 26];
        for (k, filter) in filters.iter_mut().enumerate() {
            let (a, b, c) = (bins[k], bins[k + 1], bins[k + 2]);
            for (j, value) in filter.iter_mut().enumerate().take(c).skip(a) {
                *value = if j < b {
                    (j - a) as f32 / (b - a) as f32
                } else {
                    (c - j) as f32 / (c - b) as f32
                };
            }
        }
        Self {
            input: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window: std::array::from_fn(|i| 0.5 - 0.5 * (2. * PI * i as f32 / 511.).cos()),
            filters,
            dct: std::array::from_fn(|k| {
                std::array::from_fn(|i| {
                    (2_f32 / 26.).sqrt() * (PI * (k + 1) as f32 * (i as f32 + 0.5) / 26.).cos()
                })
            }),
        }
    }
}

impl Mfcc {
    pub(super) fn extract(&mut self, samples: &[f32; 512]) -> Template {
        for i in 0..512 {
            self.input[i] =
                (samples[i] - if i > 0 { 0.97 * samples[i - 1] } else { 0. }) * self.window[i];
        }
        self.fft
            .process_with_scratch(&mut self.input, &mut self.spectrum, &mut self.scratch)
            .expect("fixed FFT buffers");
        let energies: [f32; 26] = std::array::from_fn(|k| {
            (self.filters[k]
                .iter()
                .zip(&self.spectrum)
                .map(|(weight, bin)| weight * bin.norm_sqr())
                .sum::<f32>()
                + 1e-9)
                .ln()
        });
        std::array::from_fn(|k| self.dct[k].iter().zip(energies).map(|(a, b)| a * b).sum())
    }
}

pub(super) fn level(samples: &[f32]) -> f32 {
    let power = samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32;
    (10. * power.max(1e-9).log10()).clamp(-90., 0.)
}
