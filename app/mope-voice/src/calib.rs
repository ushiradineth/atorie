//! Seven sample-timed steps. Raw blocks exist only in memory during calibration.
//! The active profile changes atomically after both module fits succeed and validate.
use crate::{
    audio::{BLOCK_SIZE, Block, SAMPLE_RATE},
    emotion::SpeechBlock,
    wire::{Message, Profile, Step},
};

pub const STEPS: [Step; 7] = [
    Step::Quiet,
    Step::Talk,
    Step::Aa,
    Step::Ih,
    Step::Ou,
    Step::Ee,
    Step::Oh,
];
const DURATIONS: [u64; 7] = [
    3 * SAMPLE_RATE,
    10 * SAMPLE_RATE,
    2 * SAMPLE_RATE,
    2 * SAMPLE_RATE,
    2 * SAMPLE_RATE,
    2 * SAMPLE_RATE,
    2 * SAMPLE_RATE,
];
/// Talk retains waveform continuity and confirmation flags for emotion windows.
/// Mouth range/vowel fits receive only confirmed speech; quiet retains all blocks.
#[derive(Debug)]
pub struct Recording {
    pub quiet: Vec<Block>,
    pub talk: Vec<SpeechBlock>,
    pub vowels: [Vec<Block>; 5],
}
struct Capture {
    step: usize,
    attempt: u8,
    elapsed: u64,
    signal: u64,
    blocks: Vec<SpeechBlock>,
    recording: Recording,
}
#[derive(Default)]
pub struct Calibrator {
    capture: Option<Capture>,
    pending: bool,
    generation: u64,
    profile: Option<Profile>,
}
impl Calibrator {
    pub fn profile(&self) -> Option<&Profile> {
        self.profile.as_ref()
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    /// Invalid external profiles never replace the active one. Loading cancels in-flight fits.
    pub fn load(&mut self, profile: Profile) -> bool {
        if !profile.valid()
            || serde_json::to_vec(&Message::Profile {
                data: Box::new(profile.clone()),
            })
            .map_or(true, |s| s.len() > 4096)
        {
            return false;
        }
        self.cancel();
        self.profile = Some(profile);
        true
    }
    pub fn start(&mut self) -> Message {
        self.cancel();
        self.capture = Some(Capture {
            step: 0,
            attempt: 0,
            elapsed: 0,
            signal: 0,
            blocks: Vec::new(),
            recording: Recording {
                quiet: Vec::new(),
                talk: Vec::new(),
                vowels: std::array::from_fn(|_| Vec::new()),
            },
        });
        self.status().unwrap()
    }
    pub fn cancel(&mut self) {
        self.capture = None;
        self.pending = false;
        self.generation = self.generation.wrapping_add(1);
    }
    pub fn status(&self) -> Option<Message> {
        self.capture.as_ref().map(|c| Message::Calib {
            step: STEPS[c.step],
            left: (DURATIONS[c.step].saturating_sub(c.elapsed)) as f32 / SAMPLE_RATE as f32,
            ok: c.attempt == 0,
        })
    }
    /// One block advances exactly 256 samples. Durations round up to a full block;
    /// each step starts afresh, with no wall-clock dependency. Three weak attempts fail.
    /// Returns a terminal/progress message and optionally a completed recording to fit.
    pub fn push(&mut self, block: &Block, speech: bool) -> (Option<Message>, Option<Recording>) {
        let Some(c) = self.capture.as_mut() else {
            return (None, None);
        };
        c.elapsed += BLOCK_SIZE as u64;
        if speech {
            c.signal += BLOCK_SIZE as u64;
        }
        c.blocks.push(SpeechBlock {
            block: block.clone(),
            speech,
        });
        if c.elapsed < DURATIONS[c.step] {
            return (self.status(), None);
        }
        let good = if c.step == 0 {
            c.signal * 10 <= c.elapsed
        } else {
            c.signal * 2 >= c.elapsed
        };
        if !good {
            c.attempt += 1;
            c.elapsed = 0;
            c.signal = 0;
            c.blocks.clear();
            if c.attempt >= 3 {
                self.capture = None;
                return (
                    Some(Message::Calib {
                        step: Step::Failed,
                        left: 0.,
                        ok: false,
                    }),
                    None,
                );
            }
            return (self.status(), None);
        }
        let blocks = std::mem::take(&mut c.blocks);
        match c.step {
            0 => c.recording.quiet = blocks.into_iter().map(|b| b.block).collect(),
            1 => c.recording.talk = blocks,
            i => {
                c.recording.vowels[i - 2] = blocks
                    .into_iter()
                    .filter(|b| b.speech)
                    .map(|b| b.block)
                    .collect()
            }
        }
        if c.step == 6 {
            self.pending = true;
            let recording = self.capture.take().unwrap().recording;
            return (None, Some(recording));
        }
        c.step += 1;
        c.attempt = 0;
        c.elapsed = 0;
        c.signal = 0;
        (self.status(), None)
    }
    /// Stale worker replies after cancel/restart are ignored. Failure preserves the old profile.
    pub fn finish(
        &mut self,
        generation: u64,
        candidate: Option<Profile>,
    ) -> Option<(Message, Option<Profile>)> {
        if !self.pending || generation != self.generation {
            return None;
        }
        self.pending = false;
        if let Some(p) = candidate
            .map(|mut p| {
                p.round_wire();
                p
            })
            .filter(|p| {
                p.valid()
                    && serde_json::to_vec(&Message::Profile {
                        data: Box::new(p.clone()),
                    })
                    .is_ok_and(|s| s.len() <= 4096)
            })
        {
            self.profile = Some(p.clone());
            Some((
                Message::Calib {
                    step: Step::Done,
                    left: 0.,
                    ok: true,
                },
                Some(p),
            ))
        } else {
            Some((
                Message::Calib {
                    step: Step::Failed,
                    left: 0.,
                    ok: false,
                },
                None,
            ))
        }
    }
}
