use super::{budget, features::Frontend};
use rten::{Model, NodeId, RunOptions, ThreadPool};
use rten_tensor::{NdTensor, TensorView, prelude::*};
use std::{io::Read, path::Path, sync::Arc};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(serde::Serialize, serde::Deserialize))]
pub(super) struct Tags {
    pub log_emotion: [f32; 5],
    pub laughter: f32,
}
/// A replacement runtime needs only this seam; no output text can cross it.
pub(super) trait Classifier: Send {
    fn predict(&mut self, samples: &[f32]) -> Result<Tags, ()>;
}

pub(super) struct SenseVoice {
    model: Model,
    inputs: [NodeId; 4],
    output: NodeId,
    pool: Arc<ThreadPool>,
    frontend: Frontend,
    neg_mean: [f32; 560],
    inv_sd: [f32; 560],
}
impl SenseVoice {
    pub fn load(path: &Path) -> Result<Self, ()> {
        const BYTES: usize = 239_233_841;
        let info = std::fs::metadata(path).map_err(|_| ())?;
        if !info.is_file() || info.len() != BYTES as u64 {
            return Err(());
        }
        // Bound allocation even if the external file grows after metadata was read.
        let mut bytes = Vec::with_capacity(BYTES + 1);
        std::fs::File::open(path)
            .map_err(|_| ())?
            .take(BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ())?;
        if super::checksum::sha256(&bytes) != super::checksum::EXPECTED {
            return Err(());
        }
        let model = Model::load(bytes).map_err(|_| ())?;
        let md = model.metadata();
        for (key, expected) in [
            ("model_type", "sense_voice_ctc"),
            ("vocab_size", "25055"),
            ("lfr_window_size", "7"),
            ("lfr_window_shift", "6"),
            ("normalize_samples", "0"),
            ("lang_auto", "0"),
            ("without_itn", "15"),
        ] {
            if md.get(key) != Some(expected) {
                return Err(());
            }
        }
        let parse = |key| -> Result<[f32; 560], ()> {
            let v: Vec<f32> = md
                .get(key)
                .ok_or(())?
                .split(',')
                .map(|s| s.trim().parse::<f32>().map_err(|_| ()))
                .collect::<Result<_, _>>()?;
            if v.iter().any(|v| !v.is_finite()) {
                return Err(());
            }
            v.try_into().map_err(|_| ())
        };
        let neg_mean = parse("neg_mean")?;
        let inv_sd = parse("inv_stddev")?;
        if inv_sd.iter().any(|x| *x <= 0.) {
            return Err(());
        }
        let inputs = ["x", "x_length", "language", "text_norm"].map(|n| model.node_id(n));
        let inputs = inputs
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ())?
            .try_into()
            .map_err(|_| ())?;
        let output = model.node_id("logits").map_err(|_| ())?;
        let pool = Arc::new(ThreadPool::with_num_threads(1));
        if !pool.run(budget::lower_priority) {
            return Err(());
        }
        Ok(Self {
            model,
            inputs,
            output,
            pool,
            frontend: Frontend::default(),
            neg_mean,
            inv_sd,
        })
    }
}
impl Classifier for SenseVoice {
    fn predict(&mut self, samples: &[f32]) -> Result<Tags, ()> {
        #[cfg(test)]
        if let Some(result) =
            super::evaluation::cached_numbers("", samples, || self.predict_uncached(samples))
        {
            return result;
        }
        self.predict_uncached(samples)
    }
}
impl SenseVoice {
    fn predict_uncached(&mut self, samples: &[f32]) -> Result<Tags, ()> {
        let features = self.frontend.extract(samples, &self.neg_mean, &self.inv_sd);
        let n = features.len() / 560;
        if n == 0 {
            return Err(());
        }
        let x = NdTensor::from_data([1, n, 560], features);
        let length = NdTensor::from_data([1], vec![n as i32]);
        let language = NdTensor::from_data([1], vec![0_i32]);
        let norm = NdTensor::from_data([1], vec![15_i32]);
        let [logits] = self
            .model
            .run_n(
                vec![
                    (self.inputs[0], x.view().into()),
                    (self.inputs[1], length.view().into()),
                    (self.inputs[2], language.view().into()),
                    (self.inputs[3], norm.view().into()),
                ],
                [self.output],
                Some(RunOptions::default().with_thread_pool(Some(self.pool.clone()))),
            )
            .map_err(|_| ())?;
        let view: TensorView<f32> = (&logits).try_into().map_err(|_| ())?;
        if view.ndim() != 3
            || view.shape()[0] != 1
            || view.shape()[1] < 3
            || view.shape()[2] != 25055
        {
            return Err(());
        }
        // Index only the two permitted rows. No iteration over the full output tensor.
        tags_from_rows(|row| (0..25055).map(|i| view[[0, row, i]]).collect())
    }
}

/// Only the six classification columns are named. There is no vocabulary/decoder.
/// Softmax denominators include every column of each permitted row, including unknown.
pub(super) fn tags_from_rows(mut row: impl FnMut(usize) -> Vec<f32>) -> Result<Tags, ()> {
    fn probabilities(mut v: Vec<f32>) -> Result<Vec<f32>, ()> {
        if v.len() != 25055 || v.iter().any(|x| !x.is_finite()) {
            return Err(());
        }
        let max = v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        v.iter_mut().for_each(|v| *v = (*v - max).exp());
        let sum: f32 = v.iter().sum();
        v.iter_mut().for_each(|v| *v /= sum);
        Ok(v)
    }
    let emotion = probabilities(row(1))?;
    let event = probabilities(row(2))?;
    Ok(Tags {
        log_emotion: [25001, 25002, 25003, 25004, 25007].map(|i| (emotion[i] + 0.0001).ln()),
        laughter: event[24997],
    })
}
