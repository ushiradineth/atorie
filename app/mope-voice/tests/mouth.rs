use mope_voice::{
    audio::Block,
    mouth::{Mouth, Processor},
    wire::Tune,
};
use std::path::Path;

fn blocks(path: &Path) -> Vec<Block> {
    let mut reader = hound::WavReader::open(path).unwrap();
    assert_eq!(reader.spec().sample_rate, 16000);
    assert_eq!(reader.spec().channels, 1);
    let samples: Vec<_> = reader
        .samples::<i16>()
        .map(|x| x.unwrap() as f32 / 32768.)
        .collect();
    samples
        .chunks(256)
        .enumerate()
        .map(|(i, chunk)| {
            let mut samples = [0.; 256];
            samples[..chunk.len()].copy_from_slice(chunk);
            Block {
                start: i as u64 * 256,
                samples,
            }
        })
        .collect()
}

#[test]
fn held_out_clips_have_normalized_weights_and_mouth_gain_is_last() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/clips");
    let mut opened = 0;
    for speaker in ["bdl", "slt"] {
        for n in 1..=10 {
            let path = dir.join(format!("{speaker}-{n:04}.wav"));
            let mut normal = Mouth::default();
            let mut large = Mouth::default();
            let mut small = Mouth::default();
            large.tune(&Tune {
                mouth: 2.,
                ..Tune::default()
            });
            small.tune(&Tune {
                mouth: 0.5,
                ..Tune::default()
            });
            for block in blocks(&path) {
                let a = normal.process(&block);
                if n == 1 {
                    let b = large.process(&block);
                    let c = small.process(&block);
                    assert_eq!(b.open, (a.open * 2.).clamp(0., 1.));
                    assert_eq!(c.open, a.open * 0.5);
                    assert_eq!(a.v, b.v);
                    assert_eq!(a.v, c.v);
                    assert_eq!(a.confirmed, b.confirmed);
                    assert_eq!(a.speech, c.speech);
                }
                assert!((a.v.iter().sum::<f32>() - 1.).abs() < 0.00001);
                assert!(a.v.iter().all(|v| v.is_finite() && (0. ..=1.).contains(v)));
                assert!(a.open.is_finite() && (0. ..=1.).contains(&a.open));
                opened += usize::from(a.open > 0.3);
            }
        }
    }
    assert!(opened > 100, "real speech must visibly open the mouth");
}

#[test]
fn generated_edges_and_stream_gap_clear_state() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/clips");
    for name in ["silence", "tone", "clicks"] {
        let mut mouth = Mouth::default();
        for block in blocks(&dir.join(format!("generated-{name}.wav"))) {
            let out = mouth.process(&block);
            assert!(out.db.is_finite());
            assert!(out.v.iter().all(|v| v.is_finite()));
            if name == "silence" {
                assert_eq!(out.open, 0.);
                assert!(!out.speech && !out.confirmed);
            }
        }
        let out = mouth.process(&Block {
            start: 100000,
            samples: [0.; 256],
        });
        assert_eq!(out.open, 0.);
        assert!(!out.speech && !out.confirmed);
    }
}

#[test]
fn fits_use_real_signal_and_reset_restores_generic_templates() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/clips");
    let talk = blocks(&dir.join("bdl-0001.wav"));
    let quiet = blocks(&dir.join("generated-silence.wav"));
    let mut mouth = Mouth::default();
    let range = mouth.fit_range(&quiet, &talk).unwrap();
    assert!(range.valid());
    assert_eq!(range.noise, -90.);
    assert!(range.hi - range.lo >= 12.);
    let fitted = mouth.fit_vowel(0, &talk).unwrap();
    assert_ne!(fitted, range.vowels[0]);
    let mut custom = range;
    custom.vowels[0] = fitted;
    mouth.load_profile(Some(&custom));
    mouth.load_profile(None);
    let mut reference = Mouth::default();
    for block in talk {
        let a = mouth.process(&block);
        let b = reference.process(&block);
        assert_eq!(a.open, b.open);
        assert_eq!(a.v, b.v);
    }
}
