use atorie_voice::{
    audio::Block,
    mouth::{Mouth, Output, Processor},
    wire::Tune,
};
use std::path::Path;

fn time(frame: usize) -> f32 {
    (frame + 1) as f32 * 0.016
}

struct Phone {
    start: f32,
    end: f32,
    name: String,
}

fn phones(path: &Path) -> Vec<Phone> {
    let mut start = 0.;
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .skip(1)
        .map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            let end = fields[0].parse().unwrap();
            let phone = Phone {
                start,
                end,
                name: fields[2].into(),
            };
            start = end;
            phone
        })
        .collect()
}

fn shape(phone: &str) -> Option<usize> {
    match phone {
        "aa" | "ah" | "ae" | "ay" | "aw" => Some(0),
        "ih" | "iy" | "ey" => Some(1),
        "uw" | "uh" | "w" => Some(2),
        "eh" => Some(3),
        "ao" | "ow" => Some(4),
        _ => None,
    }
}

#[derive(Default, Debug)]
struct Labels {
    closed: [[usize; 2]; 3],
    vowels: [usize; 2],
    shapes: [[usize; 2]; 5],
    coverage: [usize; 2],
    onsets: Vec<f32>,
}

impl Labels {
    fn score(&mut self, labels: &[Phone], output: &[Output]) {
        let mut previous = "pau";
        for phone in labels {
            let samples: Vec<_> = output
                .iter()
                .enumerate()
                .filter_map(|(i, o)| {
                    let t = time(i);
                    (t > phone.start + 0.016 && t <= phone.end + 0.05).then_some(o)
                })
                .collect();
            if let Some(k) = ["m", "b", "p"].iter().position(|p| *p == phone.name) {
                assert!(!samples.is_empty());
                self.closed[k][1] += 1;
                self.closed[k][0] += usize::from(samples.iter().any(|o| o.open < 0.15));
            }
            if let Some(k) = shape(&phone.name).filter(|_| phone.end - phone.start >= 0.05) {
                self.vowels[1] += 1;
                self.vowels[0] += usize::from(samples.iter().any(|o| o.open > 0.3));
                for (i, o) in output.iter().enumerate() {
                    let t = time(i);
                    // The analysis window is centred 16 ms before its output time.
                    let center = t - 0.016;
                    let margin = 0.3 * (phone.end - phone.start);
                    if center >= phone.start + margin && center <= phone.end - margin {
                        let dominant = (0..5).max_by(|&a, &b| o.v[a].total_cmp(&o.v[b])).unwrap();
                        self.shapes[k][1] += 1;
                        self.shapes[k][0] += usize::from(dominant == k);
                    }
                }
            }
            let vowel = (shape(&phone.name).is_some() && phone.name != "w") || phone.name == "er";
            if vowel && phone.end - phone.start > 0.04 {
                for (i, o) in output.iter().enumerate() {
                    let t = time(i);
                    if t > phone.start + 0.02 && t <= phone.end {
                        self.coverage[1] += 1;
                        self.coverage[0] += usize::from(o.speech);
                    }
                }
                if previous == "pau" {
                    let first = output
                        .iter()
                        .enumerate()
                        .find(|(i, o)| o.speech && time(*i) > phone.start - 0.02);
                    self.onsets.push(
                        first.map_or(999., |(i, _)| ((time(i) - phone.start) * 1000.).max(0.)),
                    );
                }
            }
            previous = &phone.name;
        }
    }
}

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
fn held_out_phone_labels_check_closure_shapes_vowels_gate_and_onset() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/clips");
    let mut labels = Labels::default();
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
            let mut output = Vec::new();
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
                output.push(a);
            }
            labels.score(&phones(&path.with_extension("lab")), &output);
        }
    }
    println!("committed phone metrics: {labels:?}");
    // These 1.8 s cold-range excerpts contain only 10/4/9 m/b/p phones;
    // the larger section 8 thresholds remain enforced by the corpus evaluation.
    for (counts, minimum) in labels.closed.iter().zip([0.5, 0.75, 0.6]) {
        assert!(counts[1] >= 4);
        assert!(
            counts[0] as f32 / counts[1] as f32 >= minimum,
            "closure: {labels:?}"
        );
    }
    assert!(labels.vowels[1] >= 90);
    assert!(labels.vowels[0] as f32 / labels.vowels[1] as f32 >= 0.95);
    assert!(labels.shapes.iter().all(|counts| counts[1] >= 10));
    let recall = labels
        .shapes
        .iter()
        .map(|[yes, total]| *yes as f32 / *total as f32)
        .sum::<f32>()
        / 5.;
    assert!(
        recall >= 0.45,
        "labelled dominant-shape recall {recall:.3} must beat .20 chance"
    );
    assert!(labels.coverage[0] as f32 / labels.coverage[1] as f32 >= 0.95);
    // Six cold-start onsets are enough for a per-onset regression bound, not
    // the 42-clip protocol's population median/p90 estimates with a 1 s lead-in.
    assert!(labels.onsets.len() >= 6);
    assert!(
        labels.onsets.iter().all(|delay| *delay <= 80.),
        "onsets: {:?}",
        labels.onsets
    );
}

#[test]
fn generated_edges_and_stream_gap_clear_state() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/clips");
    for name in ["silence", "tone", "clicks"] {
        let mut mouth = Mouth::default();
        if name == "tone" {
            mouth.tune(&Tune {
                gate: -20.,
                ..Tune::default()
            });
        }
        for mut block in blocks(&dir.join(format!("generated-{name}.wav"))) {
            if name == "tone" {
                block.samples.iter_mut().for_each(|x| *x *= 0.25);
            }
            let out = mouth.process(&block);
            assert!(out.db.is_finite());
            assert!(out.v.iter().all(|v| v.is_finite()));
            if name == "silence" || name == "tone" {
                assert_eq!(out.open, 0.);
                assert!(!out.speech && !out.confirmed);
            }
            if name == "tone" {
                assert!(
                    out.db > -40.,
                    "the closed-gate test must contain audible energy"
                );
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
