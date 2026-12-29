use atorie_voice::{
    audio::Block,
    emotion::{Emotion, Processor, ProfilePart},
    wire::{Fault, Mode, Mood, Tune},
};
use std::path::Path;

#[test]
fn absent_missing_corrupt_and_wrong_model_keep_basic() {
    let (engine, fault) = Emotion::new(None);
    assert_eq!(engine.mode(), Mode::Basic);
    assert_eq!(fault, None);
    let (engine, fault) = Emotion::new(Some(Path::new("/nonexistent/emotion-test-model")));
    assert_eq!(engine.mode(), Mode::Basic);
    assert_eq!(fault, Some(Fault::ModelBad));
    // A committed numeric reference is a corrupt model, without temporary audio/files.
    let (engine, fault) = Emotion::new(Some(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/emotion/model-reference.json"
    ))));
    assert_eq!(engine.mode(), Mode::Basic);
    assert_eq!(fault, Some(Fault::ModelBad));
}
#[cfg(unix)]
#[test]
fn device_node_is_rejected_without_reading_forever() {
    let (e, fault) = Emotion::new(Some(Path::new("/dev/zero")));
    assert_eq!(e.mode(), Mode::Basic);
    assert_eq!(fault, Some(Fault::ModelBad));
}

fn tone(start: u64, hz: f32, amplitude: f32) -> Block {
    Block {
        start,
        samples: std::array::from_fn(|i| {
            ((start + i as u64) as f32 * hz * std::f32::consts::TAU / 16000.).sin() * amplitude
        }),
    }
}
#[test]
fn cold_start_profile_hype_silence_and_gap_reset() {
    let mut e = Emotion::default();
    let mut output = None;
    for start in (0..32000).step_by(256) {
        output = e.process(&tone(start, 200., 0.1), true);
    }
    assert_eq!(output.as_ref().unwrap().mood, Mood::Neutral);
    let p = ProfilePart {
        mean: [-50., 0., 0., 0., 0., 0., 0., 0.],
        sd: [0.; 8],
    };
    e.load_profile(Some(&p));
    // Basic hype needs three consecutive analysed windows, one a second: four seconds of tone.
    for start in (32000..96000).step_by(256) {
        output = e.process(&tone(start, 200., 0.1), true);
    }
    let o = output.as_ref().unwrap();
    assert_eq!(o.mood, Mood::Hype);
    assert_eq!(o.valence, 0.);
    assert!(!o.laugh);
    // Max hold cannot defeat ten seconds of silence.
    e.tune(&Tune {
        hold: 20.,
        ..Tune::default()
    });
    // Contiguous with the speech above, so this is silence, not a source gap; it runs past 10 s.
    for start in (96000..272128).step_by(256) {
        output = e.process(
            &Block {
                start,
                samples: [0.; 256],
            },
            false,
        );
    }
    assert_eq!(output.as_ref().unwrap().mood, Mood::Neutral);
    let o = e.process(&tone(300000, 200., 0.1), true).unwrap();
    assert_eq!(o.mood, Mood::Neutral);
}
#[test]
fn fitting_rejects_short_or_gapped_talk() {
    let mut e = Emotion::default();
    assert!(e.fit_baseline(&[]).is_none());
    let talk: Vec<_> = (0..100)
        .map(|i| atorie_voice::emotion::SpeechBlock {
            block: tone(i * 512, 200., 0.1),
            speech: true,
        })
        .collect();
    assert!(e.fit_baseline(&talk).is_none());
}
#[test]
fn actual_engine_worker_emits_only_protocol_and_drains_before_eof_reset() {
    use atorie_voice::{
        audio::Event,
        engine::Engine,
        mouth::Mouth,
        wire::{Command, Profile},
    };
    use std::{
        io::{self, Write},
        sync::{Arc, Mutex},
        thread,
        time::{Duration, Instant},
    };
    #[derive(Clone)]
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let sink = Sink(Arc::default());
    // Fast replay uses the fixed simulated run cost, as main.rs does for --fast, so the
    // three-window hype schedule does not depend on how loaded the machine is.
    let mut engine = Engine::new(
        Mouth::default(),
        sink.clone(),
        || Emotion::for_run(None, true),
        true,
    );
    // Only a hang guard: the replay itself is fast and deterministic.
    let deadline = Instant::now() + Duration::from_secs(60);
    while !engine.initialized() {
        assert!(Instant::now() < deadline);
        engine.poll().unwrap();
        thread::sleep(Duration::from_millis(1));
    }
    engine
        .command(Command::Profile {
            data: Box::new(Profile {
                version: 1,
                mouth: Default::default(),
                emotion: ProfilePart {
                    mean: [-50., 0., 0., 0., 0., 0., 0., 0.],
                    sd: [0.; 8],
                },
            }),
        })
        .unwrap();
    engine.event(Event::Opened).unwrap();
    // Speech, not a tone: the mouth's confirmed-speech gate (Silero) is what reaches emotion.
    // The committed CMU ARCTIC clip is repeated so three consecutive windows exist for basic hype.
    let clip = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/clips/bdl-0001.wav");
    let speech: Vec<f32> = hound::WavReader::open(clip)
        .unwrap()
        .samples::<i16>()
        .map(|s| f32::from(s.unwrap()) / 32768.)
        .collect();
    let blocks = speech.len().div_ceil(256);
    for rep in 0..4 {
        for i in 0..blocks {
            let mut samples = [0.; 256];
            for (j, x) in samples.iter_mut().enumerate() {
                *x = speech.get(i * 256 + j).copied().unwrap_or(0.);
            }
            let start = ((rep * blocks + i) * 256) as u64;
            engine
                .event(Event::Block(atorie_voice::audio::Block { start, samples }))
                .unwrap();
        }
    }
    engine.event(Event::End).unwrap();
    loop {
        engine.poll().unwrap();
        let lines: Vec<serde_json::Value> = sink
            .0
            .lock()
            .unwrap()
            .split(|b| *b == b'\n')
            .filter(|b| !b.is_empty())
            .map(|b| serde_json::from_slice(b).unwrap())
            .collect();
        assert!(
            lines
                .iter()
                .all(|l| ["ready", "mouth", "mood", "meter"].contains(&l["t"].as_str().unwrap()))
        );
        let hype = lines
            .iter()
            .any(|l| l["t"] == "mood" && l["mood"] == "hype");
        if hype
            && lines
                .last()
                .is_some_and(|l| l["t"] == "mood" && l["mood"] == "neutral")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "emotion did not drain to neutral"
        );
        thread::sleep(Duration::from_millis(1));
    }
}
