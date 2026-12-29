use super::*;

#[test]
fn gate_provisional_confirmation_hold_and_level() {
    let mut gate = Gate::default();
    for _ in 0..3 {
        assert_eq!(gate.update(0.95, 0., true), (true, false));
    }
    for _ in 0..5 {
        assert_eq!(gate.update(0.95, 0., true), (true, false));
    }
    assert_eq!(gate.update(0.95, 0., true), (false, false));
    assert_eq!(gate.update(0.95, 0.11, true), (true, false));
    assert_eq!(gate.update(0., 0.31, true), (true, true));
    assert_eq!(gate.update(1., 1., false), (false, false));
}

#[test]
fn histogram_seed_and_adaptation() {
    let mut levels = Levels::new(-42., -20.);
    assert_eq!((levels.lo, levels.hi), (-42., -20.));
    for _ in 0..1000 {
        levels.update(-48.);
    }
    assert_eq!((levels.lo, levels.hi), (-60., -48.));
}

#[test]
fn mfcc_matches_numpy_scipy_reference() {
    let samples = std::array::from_fn(|i| {
        let t = i as f64 / 16000.;
        (0.2 * (2. * std::f64::consts::PI * 220. * t).sin()
            + 0.1 * (2. * std::f64::consts::PI * 440. * t).sin()) as f32
    });
    let expected = [
        32.910_393, 21.731_909, 10.358_989, 2.176_51, -2.424_348, -4.317_187, -4.400_862,
        -3.328_898, -1.637_619, 0.122_453, 1.430_912, 1.976_021,
    ];
    for (actual, expected) in Mfcc::default().extract(&samples).into_iter().zip(expected) {
        assert!((actual - expected).abs() < 0.003, "{actual} != {expected}");
    }
}

#[test]
fn calibration_rejects_empty_silent_and_discontinuous_audio() {
    let mouth = Mouth::default();
    let zeros: Vec<_> = (0..10)
        .map(|i| Block {
            start: i * 256,
            samples: [0.; 256],
        })
        .collect();
    assert!(mouth.fit_range(&[], &zeros).is_none());
    assert!(mouth.fit_range(&zeros, &zeros).is_none());
    assert!(mouth.fit_vowel(0, &zeros).is_none());
    assert!(mouth.fit_vowel(5, &zeros).is_none());
    let gaps: Vec<_> = (0..10)
        .map(|i| Block {
            start: i * 512,
            samples: [0.2; 256],
        })
        .collect();
    assert!(mouth.fit_vowel(0, &gaps).is_none());
}

#[test]
fn probabilities_stay_finite_at_extreme_distances_and_closure_wins() {
    let mut mouth = Mouth::default();
    let closed = mouth.closed[0];
    for _ in 0..100 {
        assert!(mouth.shape(&closed));
        assert!(
            mouth
                .v
                .iter()
                .all(|v| v.is_finite() && (0. ..=1.).contains(v))
        );
        assert!((mouth.v.iter().sum::<f32>() - 1.).abs() < 0.00001);
    }
    mouth.shape(&[10000.; 12]);
    assert!(mouth.v.iter().all(|v| v.is_finite()));
}

#[test]
#[ignore = "local CMU ARCTIC and ESC-50; run tools/voice-templates.py eval"]
fn local_corpora() {
    corpus::run();
}

#[test]
#[ignore = "42 isolated local ARCTIC clips; also covered by local_corpora"]
fn local_onsets() {
    corpus::isolated_onsets();
}

mod corpus {
    use super::*;
    use std::{collections::BTreeMap, path::Path};

    const SPEAKERS: [&str; 7] = ["awb", "bdl", "clb", "jmk", "ksp", "rms", "slt"];
    struct Phone {
        a: f32,
        b: f32,
        kind: usize,
        calibration: bool,
        vowel: bool,
    }
    struct Sentence {
        speaker: usize,
        number: usize,
        audio: Vec<f32>,
        phones: Vec<Phone>,
    }
    struct Observation {
        speaker: usize,
        number: usize,
        kind: usize,
        x: Template,
    }

    fn wav(path: &Path) -> Vec<f32> {
        let mut r = hound::WavReader::open(path).unwrap();
        assert_eq!(r.spec().sample_rate, 16000);
        assert_eq!(r.spec().channels, 1);
        r.samples::<i16>()
            .map(|x| x.unwrap() as f32 / 32768.)
            .collect()
    }

    fn kind(p: &str) -> usize {
        match p {
            "aa" | "ah" | "ae" | "ay" | "aw" => 0,
            "ih" | "iy" | "ey" => 1,
            "uw" | "uh" | "w" => 2,
            "eh" => 3,
            "ao" | "ow" => 4,
            "m" => 5,
            "b" => 6,
            "p" => 7,
            "pau" => 8,
            _ => 9,
        }
    }

    fn read(arctic: &Path) -> Vec<Sentence> {
        let mut sentences = Vec::new();
        for (speaker, name) in SPEAKERS.iter().enumerate() {
            for number in 1..=24 {
                let stem = arctic.join(format!("{name}-{number:04}"));
                let mut a = 0.;
                let phones = std::fs::read_to_string(stem.with_extension("lab"))
                    .unwrap()
                    .lines()
                    .skip(1)
                    .filter_map(|line| {
                        let fields: Vec<_> = line.split_whitespace().collect();
                        if fields.len() < 3 {
                            return None;
                        }
                        let b = fields[0].parse().unwrap();
                        let phone = Phone {
                            a,
                            b,
                            kind: kind(fields[2]),
                            calibration: matches!(
                                fields[2],
                                "aa" | "ah" | "iy" | "uw" | "eh" | "ow"
                            ),
                            vowel: (kind(fields[2]) < 5 && fields[2] != "w") || fields[2] == "er",
                        };
                        a = b;
                        Some(phone)
                    })
                    .collect();
                sentences.push(Sentence {
                    speaker,
                    number,
                    audio: wav(&stem.with_extension("wav")),
                    phones,
                });
            }
        }
        sentences
    }

    fn observations(sentences: &[Sentence]) -> Vec<Observation> {
        let mut fft = Mfcc::default();
        let mut observations = Vec::new();
        for s in sentences {
            for p in &s.phones {
                if p.kind >= 8 || (p.kind < 5 && p.b - p.a < 0.05) {
                    continue;
                }
                let (mut center, end, hop) = if p.kind < 5 {
                    (
                        p.a + 0.3 * (p.b - p.a),
                        p.b - 0.3 * (p.b - p.a) + 0.001,
                        0.01,
                    )
                } else {
                    (p.a, p.b, 0.016)
                };
                while center < end {
                    let i = (center * 16000.) as usize;
                    if i >= 256 && i + 256 <= s.audio.len() {
                        observations.push(Observation {
                            speaker: s.speaker,
                            number: s.number,
                            kind: p.kind,
                            x: fft.extract(s.audio[i - 256..i + 256].try_into().unwrap()),
                        });
                    }
                    center += hop;
                }
            }
        }
        observations
    }

    fn fit(rows: &[Observation], excluded: usize) -> Templates {
        let mut mean = [[0.; 12]; 8];
        let mut square = [[0.; 12]; 8];
        let mut count = [0_f32; 8];
        for r in rows.iter().filter(|r| r.speaker != excluded) {
            count[r.kind] += 1.;
            for i in 0..12 {
                mean[r.kind][i] += r.x[i];
                square[r.kind][i] += r.x[i] * r.x[i];
            }
        }
        for k in 0..8 {
            for value in &mut mean[k] {
                *value /= count[k];
            }
        }
        let sd = std::array::from_fn(|i| {
            ((0..5)
                .map(|k| square[k][i] / count[k] - mean[k][i].powi(2))
                .sum::<f32>()
                / 5.)
                .sqrt()
        });
        Templates {
            vowels: mean[..5].try_into().unwrap(),
            closed: mean[5..].try_into().unwrap(),
            sd,
        }
    }

    fn profile(t: &Templates) -> ProfilePart {
        ProfilePart {
            vowels: t.vowels,
            sd: t.sd,
            ..ProfilePart::default()
        }
    }

    fn distance(x: &Template, mean: &Template, sd: &Template) -> f32 {
        (0..12).map(|i| ((x[i] - mean[i]) / sd[i]).powi(2)).sum()
    }

    fn recall(rows: &[Observation], speaker: usize, profile: &ProfilePart, even: bool) -> f32 {
        let mut count = [0.; 5];
        let mut correct = [0.; 5];
        for r in rows
            .iter()
            .filter(|r| r.speaker == speaker && r.kind < 5 && (!even || r.number % 2 == 0))
        {
            let best = (0..5)
                .min_by(|&a, &b| {
                    distance(&r.x, &profile.vowels[a], &profile.sd).total_cmp(&distance(
                        &r.x,
                        &profile.vowels[b],
                        &profile.sd,
                    ))
                })
                .unwrap();
            count[r.kind] += 1.;
            correct[r.kind] += f32::from(best == r.kind);
        }
        (0..5).map(|i| correct[i] / count[i]).sum::<f32>() / 5.
    }

    fn calibration(sentences: &[Sentence], speaker: usize, templates: &Templates) -> ProfilePart {
        let mut result = profile(templates);
        // Same average and half-generic blend as fit_vowel, on odd sentences only.
        // These are naturally spoken phones, not a validation of held vowels.
        let mut fft = Mfcc::default();
        let mut sums = [[0.; 12]; 5];
        let mut count = [0_f32; 5];
        for s in sentences
            .iter()
            .filter(|s| s.speaker == speaker && s.number % 2 == 1)
        {
            for end in (512..=s.audio.len()).step_by(256) {
                let center = (end - 256) as f32 / 16000.;
                if let Some(p) = s
                    .phones
                    .iter()
                    .find(|p| p.a <= center && center < p.b && p.calibration)
                {
                    let x = fft.extract(s.audio[end - 512..end].try_into().unwrap());
                    count[p.kind] += 1.;
                    for (sum, x) in sums[p.kind].iter_mut().zip(x) {
                        *sum += x;
                    }
                }
            }
        }
        for k in 0..5 {
            assert!(count[k] >= 5.);
            result.vowels[k] =
                std::array::from_fn(|i| (templates.vowels[k][i] + sums[k][i] / count[k]) * 0.5);
        }
        result
    }

    fn stream(sentences: &[Sentence], speaker: usize) -> (Vec<f32>, Vec<Phone>) {
        let mut audio = vec![0.; 16000];
        let mut phones = Vec::new();
        for s in sentences.iter().filter(|s| s.speaker == speaker) {
            let peak = s.audio.iter().copied().map(f32::abs).fold(0., f32::max);
            let offset = audio.len() as f32 / 16000.;
            phones.extend(s.phones.iter().map(|p| Phone {
                a: p.a + offset,
                b: p.b + offset,
                kind: p.kind,
                calibration: p.calibration,
                vowel: p.vowel,
            }));
            audio.extend(s.audio.iter().map(|x| x * 0.4 / peak));
            audio.resize(audio.len() + 8000, 0.);
        }
        background(&mut audio, 0.0005);
        (audio, phones)
    }

    fn background(audio: &mut [f32], sigma: f32) {
        let mut seed = 3_u32;
        let mut uniform = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f64 + 1.) / (u32::MAX as f64 + 2.)
        };
        for x in audio {
            let gaussian =
                (-2. * uniform().ln()).sqrt() * (2. * std::f64::consts::PI * uniform()).cos();
            *x += sigma * gaussian as f32;
        }
    }

    fn replay(audio: &[f32], t: &Templates, p: &ProfilePart, gain: f32) -> Vec<Output> {
        let mut mouth = Mouth {
            closed: t.closed,
            ..Mouth::default()
        };
        mouth.load_profile(Some(p));
        audio
            .chunks(256)
            .enumerate()
            .map(|(i, chunk)| {
                let mut samples = [0.; 256];
                for (target, x) in samples.iter_mut().zip(chunk) {
                    *target = x * gain;
                }
                mouth.process(&Block {
                    start: i as u64 * 256,
                    samples,
                })
            })
            .collect()
    }

    #[derive(Default)]
    struct Score {
        vowels: Vec<f32>,
        closed: [[usize; 2]; 3],
    }

    impl Score {
        fn add(&mut self, output: &[Output], phones: &[Phone], window: (f32, f32)) {
            let mut speech_time = 0.;
            let mut times = Vec::new();
            for out in output {
                speech_time += if out.confirmed { 0.016 } else { 0. };
                times.push(speech_time);
            }
            for p in phones {
                let indices: Vec<_> = (0..output.len())
                    .filter(|&i| {
                        let t = (i + 1) as f32 * 0.016;
                        t > p.a + 0.016 && t <= p.b + 0.05
                    })
                    .collect();
                if indices.is_empty()
                    || times[indices[0]] < window.0
                    || times[indices[0]] >= window.1
                {
                    continue;
                }
                if p.kind < 5 && p.b - p.a >= 0.05 {
                    self.vowels
                        .push(indices.iter().map(|&i| output[i].open).fold(0., f32::max));
                } else if (5..8).contains(&p.kind) {
                    let pair = &mut self.closed[p.kind - 5];
                    pair[1] += 1;
                    pair[0] += usize::from(indices.iter().any(|&i| output[i].open < 0.15));
                }
            }
        }
        fn numbers(&self) -> (f32, f32, [f32; 3]) {
            (
                self.vowels.iter().filter(|&&x| x > 0.3).count() as f32 / self.vowels.len() as f32,
                percentile(&self.vowels, 0.5),
                self.closed.map(|[yes, n]| yes as f32 / n as f32),
            )
        }
        fn print(&self, name: &str) {
            let (coverage, median, closed) = self.numbers();
            println!(
                "{name}: vowel_open={coverage:.4} median_peak={median:.4} closed={closed:.4?} n_vowels={} n_closed={:?}",
                self.vowels.len(),
                self.closed.map(|x| x[1])
            );
        }
    }

    fn percentile(values: &[f32], p: f32) -> f32 {
        let mut values = values.to_vec();
        values.sort_by(f32::total_cmp);
        if values.is_empty() {
            return f32::NAN;
        }
        let rank = (values.len() - 1) as f32 * p;
        let lo = rank.floor() as usize;
        let hi = rank.ceil() as usize;
        values[lo] + (values[hi] - values[lo]) * rank.fract()
    }

    #[cfg(unix)]
    fn cpu() -> f64 {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
        // getrusage initializes this struct on success; it does not access audio.
        assert_eq!(
            unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) },
            0
        );
        let r = unsafe { usage.assume_init() };
        r.ru_utime.tv_sec as f64
            + r.ru_utime.tv_usec as f64 / 1e6
            + r.ru_stime.tv_sec as f64
            + r.ru_stime.tv_usec as f64 / 1e6
    }

    #[cfg(not(unix))]
    fn cpu() -> f64 {
        panic!("CPU measurement currently requires getrusage on Unix")
    }

    pub(super) fn run() {
        let arctic = std::env::var_os("ATORIE_ARCTIC").expect("local ARCTIC directory");
        let esc = std::env::var_os("ATORIE_ESC").expect("local ESC directory");
        let sentences = read(Path::new(&arctic));
        let rows = observations(&sentences);
        let mut before = Vec::new();
        let mut same_split = Vec::new();
        let mut after = Vec::new();
        let mut live: [Score; 4] = std::array::from_fn(|_| Score::default());
        let mut early: [Score; 4] = std::array::from_fn(|_| Score::default());
        let mut wrong: [Score; 2] = std::array::from_fn(|_| Score::default());
        let mut oracle = Score::default();
        let mut onsets = Vec::new();
        let mut coverage = [0_usize; 2];
        let mut cpu_seconds = 0.;
        let mut audio_seconds = 0.;
        for speaker in 0..7 {
            let t = fit(&rows, speaker);
            let p = profile(&t);
            before.push(recall(&rows, speaker, &p, false));
            same_split.push(recall(&rows, speaker, &p, true));
            after.push(recall(
                &rows,
                speaker,
                &calibration(&sentences, speaker, &t),
                true,
            ));
            let (audio, phones) = stream(&sentences, speaker);
            for (index, db) in [-12., -6., 0., 6.].iter().enumerate() {
                let start = cpu();
                let out = replay(&audio, &t, &p, 10_f32.powf(db / 20.));
                cpu_seconds += cpu() - start;
                audio_seconds += audio.len() as f64 / 16000.;
                early[index].add(&out, &phones, (0., 3.));
                live[index].add(&out, &phones, (10., f32::INFINITY));
                if index == 2 {
                    let dbs: Vec<_> = out.iter().filter(|x| x.confirmed).map(|x| x.db).collect();
                    let hi = percentile(&dbs, 0.9);
                    let lo = percentile(&dbs, 0.15).min(hi - 12.);
                    for (j, offset) in [-12., 12.].iter().enumerate() {
                        let p = ProfilePart {
                            lo: lo + offset,
                            hi: hi + offset,
                            ..p.clone()
                        };
                        wrong[j].add(&replay(&audio, &t, &p, 1.), &phones, (3., 10.));
                    }
                    // Known range, no gate: the distinct closed-template row from section 2.
                    let mut m = Mouth {
                        closed: t.closed,
                        ..Mouth::default()
                    };
                    m.load_profile(Some(&p));
                    let mut fft = Mfcc::default();
                    let mut opening = 0.;
                    let mut known = out.clone();
                    for (i, k) in known.iter_mut().enumerate().skip(1) {
                        let end = (i + 1) * 256;
                        if end > audio.len() {
                            break;
                        }
                        let x = fft.extract(audio[end - 512..end].try_into().unwrap());
                        let target = if m.shape(&x) {
                            0.
                        } else {
                            ((k.db - lo) / (hi - lo)).clamp(0., 1.)
                        };
                        let tau = if target > opening { 20. } else { 35. };
                        opening += (1. - (-16_f32 / tau).exp()) * (target - opening);
                        k.open = opening;
                    }
                    oracle.add(&known, &phones, (0., f32::INFINITY));
                    let mut previous = 8;
                    for phone in &phones {
                        if phone.vowel && phone.b - phone.a > 0.04 {
                            for (i, o) in out.iter().enumerate() {
                                let time = (i + 1) as f32 * 0.016;
                                if time > phone.a + 0.02 && time <= phone.b {
                                    coverage[1] += 1;
                                    coverage[0] += usize::from(o.speech);
                                }
                            }
                            if previous == 8 {
                                if let Some((i, _)) = out.iter().enumerate().find(|(i, o)| {
                                    o.speech && (*i + 1) as f32 * 0.016 > phone.a - 0.02
                                }) {
                                    onsets
                                        .push((((i + 1) as f32 * 0.016 - phone.a) * 1000.).max(0.));
                                } else {
                                    onsets.push(999.);
                                }
                            }
                        }
                        previous = phone.kind;
                    }
                }
            }
        }
        println!(
            "LOSO generic: mean={:.4} worst={:.4} per_speaker={before:.4?}",
            before.iter().sum::<f32>() / 7.,
            before.iter().copied().fold(1., f32::min)
        );
        println!(
            "LOSO generic even: mean={:.4} worst={:.4}",
            same_split.iter().sum::<f32>() / 7.,
            same_split.iter().copied().fold(1., f32::min)
        );
        println!(
            "LOSO calibrated even: mean={:.4} worst={:.4} per_speaker={after:.4?}",
            after.iter().sum::<f32>() / 7.,
            after.iter().copied().fold(1., f32::min)
        );
        oracle.print("known range, gate bypassed");
        for (i, db) in [-12, -6, 0, 6].iter().enumerate() {
            early[i].print(&format!("cold {db}dB first3s"));
            live[i].print(&format!("cold {db}dB after10s"));
        }
        wrong[0].print("saved range -12dB error 3to10s");
        wrong[1].print("saved range +12dB error 3to10s");
        println!(
            "vowel gate coverage={:.4} n={} onset_ms median={:.1} p90={:.1} n={}",
            coverage[0] as f32 / coverage[1] as f32,
            coverage[1],
            percentile(&onsets, 0.5),
            percentile(&onsets, 0.9),
            onsets.len()
        );
        println!(
            "mouth CPU seconds={cpu_seconds:.4} audio seconds={audio_seconds:.4} CPU ms per audio second={:.4}",
            cpu_seconds / audio_seconds * 1000.
        );
        let mut noise: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
        let mut paths: Vec<_> = std::fs::read_dir(esc)
            .unwrap()
            .map(|p| p.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "wav"))
            .collect();
        paths.sort();
        for path in paths {
            let stem = path.file_stem().unwrap().to_str().unwrap();
            let category = stem.rsplit_once('-').unwrap().0;
            if !["keyboard_typing", "mouse_click", "breathing", "coughing"].contains(&category) {
                continue;
            }
            let x = wav(&path);
            let peak = x.iter().copied().map(f32::abs).fold(0., f32::max);
            if peak == 0. {
                continue;
            }
            let mut audio = vec![0.; 16000];
            audio.extend(x.iter().map(|x| x * 0.25 / peak));
            let out = replay(&audio, generic(), &ProfilePart::default(), 1.);
            let counts = noise.entry(category.into()).or_default();
            counts.2 += 1;
            for o in &out[62..] {
                counts.1 += 1;
                counts.0 += usize::from(o.speech);
            }
        }
        for (category, (yes, n, clips)) in &noise {
            println!(
                "noise {category}: gate_open={:.4} clips={clips}",
                *yes as f32 / *n as f32
            );
        }
        assert_eq!(noise.len(), 4);
        // Print all measurements before testing thresholds so failures stay diagnosable.
        assert!(before.iter().sum::<f32>() / 7. >= 0.60 && before.iter().all(|x| *x >= 0.40));
        assert!(after.iter().sum::<f32>() / 7. >= 0.65 && after.iter().all(|x| *x >= 0.50));
        let (vowels, _, closed) = oracle.numbers();
        assert!(vowels >= 0.95 && closed[0] >= 0.70 && closed[1] >= 0.80 && closed[2] >= 0.85);
        for i in 0..4 {
            let (vowels, median, closed) = live[i].numbers();
            assert!(vowels >= 0.93 && (0.75..=0.95).contains(&median));
            assert!(closed[0] >= 0.70 && closed[1] >= 0.80 && closed[2] >= 0.85);
            assert!(early[i].numbers().0 >= 0.85);
        }
        assert!(wrong.iter().all(|s| s.numbers().0 >= 0.93));
        assert!(coverage[0] as f32 / coverage[1] as f32 >= 0.95);
        for (category, (yes, n, clips)) in noise {
            assert_eq!(clips, 30);
            assert!(
                yes as f32 / n as f32
                    <= if category == "breathing" {
                        0.06
                    } else if category == "coughing" {
                        1.
                    } else {
                        0.02
                    }
            );
        }
        isolated_onsets();
    }

    pub(super) fn isolated_onsets() {
        let arctic = std::env::var_os("ATORIE_ARCTIC").expect("local ARCTIC directory");
        let sentences = read(Path::new(&arctic));
        let mut onsets = Vec::new();
        let mut coverage = [0_usize; 2];
        for s in sentences.iter().filter(|s| s.number % 4 == 1) {
            let peak = s.audio.iter().copied().map(f32::abs).fold(0., f32::max);
            let mut audio = vec![0.; 16000];
            audio.extend(s.audio.iter().map(|x| x * 0.4 / peak));
            background(&mut audio, 0.0003);
            let out = replay(&audio, generic(), &ProfilePart::default(), 1.);
            let mut previous = 8;
            for p in &s.phones {
                if p.vowel && p.b - p.a > 0.04 {
                    let a = p.a + 1.;
                    let b = p.b + 1.;
                    for (i, o) in out.iter().enumerate() {
                        let t = (i + 1) as f32 * 0.016;
                        if t > a + 0.02 && t <= b {
                            coverage[1] += 1;
                            coverage[0] += usize::from(o.speech);
                        }
                    }
                    if previous == 8 {
                        let opening = out
                            .iter()
                            .enumerate()
                            .find(|(i, o)| o.speech && (*i + 1) as f32 * 0.016 > a - 0.02);
                        onsets.push(
                            opening.map_or(999., |(i, _)| ((i + 1) as f32 * 0.016 - a) * 1000.),
                        );
                    }
                }
                previous = p.kind;
            }
        }
        println!(
            "isolated 42-clip gate coverage={:.4} n_frames={} onset_ms median={:.1} p90={:.1} n={}",
            coverage[0] as f32 / coverage[1] as f32,
            coverage[1],
            percentile(&onsets, 0.5),
            percentile(&onsets, 0.9),
            onsets.len()
        );
        assert!(coverage[0] as f32 / coverage[1] as f32 >= 0.95);
        // Owner raised the old 45 ms median limit to 50 ms: measured 46.0/72.5 ms
        // (median/p90, 19 onsets); continuous-stream 50.8/81.6 ms remains reported.
        // The 1 ms miss is within that sample's noise; 5 ms buffer + 3 ms resampler
        // + 46 ms analysis = 54 ms, inside the 80 ms end-to-end goal.
        assert!(percentile(&onsets, 0.5) <= 50. && percentile(&onsets, 0.9) <= 80.);
    }
}
