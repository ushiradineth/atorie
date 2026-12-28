use rten::{Model, NodeId};
use rten_tensor::{AsView, Tensor};
use std::sync::{Arc, OnceLock};

// Official Silero v6.3, MIT. Provenance and full licence: tests/clips/ATTRIBUTION.md.
// The shared model is immutable; context and recurrent state belong to each stream.
struct Network {
    model: Model,
    input: NodeId,
    state: NodeId,
    sr: NodeId,
    output: NodeId,
    state_n: NodeId,
}

pub(super) struct Silero {
    network: Arc<Network>,
    context: [f32; 64],
    state: Tensor<f32>,
    first_half: bool,
    chunk: [f32; 512],
    probability: f32,
}

impl Default for Silero {
    fn default() -> Self {
        static MODEL: OnceLock<Arc<Network>> = OnceLock::new();
        let network = MODEL.get_or_init(|| {
            let model = Model::load_static_slice(include_bytes!("../../assets/silero_vad.onnx"))
                .expect("validated embedded Silero model");
            Arc::new(Network {
                input: model.node_id("input").expect("Silero input"),
                state: model.node_id("state").expect("Silero state"),
                sr: model.node_id("sr").expect("Silero sample rate"),
                output: model.node_id("output").expect("Silero probability"),
                state_n: model.node_id("stateN").expect("Silero next state"),
                model,
            })
        });
        Self {
            network: network.clone(),
            context: [0.; 64],
            state: Tensor::zeros(&[2, 1, 128]),
            first_half: true,
            chunk: [0.; 512],
            probability: 0.,
        }
    }
}

impl Silero {
    pub(super) fn update(&mut self, samples: &[f32; 256]) -> f32 {
        if self.first_half {
            self.chunk[..256].copy_from_slice(samples);
        } else {
            self.chunk[256..].copy_from_slice(samples);
            let mut input = Vec::with_capacity(576);
            input.extend(self.context);
            input.extend(self.chunk);
            let audio = Tensor::from_data(&[1, 576], input);
            let sr = Tensor::from(16000_i32);
            let n = &self.network;
            let [probability, state] = n
                .model
                .run_n(
                    vec![
                        (n.input, audio.into()),
                        (n.state, (&self.state).into()),
                        (n.sr, sr.into()),
                    ],
                    [n.output, n.state_n],
                    None,
                )
                .expect("validated Silero inputs and operators");
            let probability: Tensor<f32> = probability.try_into().expect("Silero float output");
            self.probability = *probability.item().expect("Silero scalar probability");
            self.state = state.try_into().expect("Silero float recurrent state");
            self.context.copy_from_slice(&self.chunk[448..]);
        }
        self.first_half = !self.first_half;
        self.probability
    }
}
