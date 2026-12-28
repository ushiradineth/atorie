//! Opt-in local corpus measurements. No recordings, labels, features or model text
//! are written. Only aggregate derived measurements are printed.
//!
//! Model outputs are recorded once per clip or speaker, then the production
//! `Emotion::process` replays them under each parameter set. Replays use the same
//! windows, guards and holds as a live stream; only the classifier answers are cached
//! in memory.
use super::*;
use rules::{Params, Ready};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

/// Speakers used to choose thresholds. Reported numbers come from the other speakers.
const ARCTIC_TUNE: [&str; 3] = ["awb", "bdl", "clb"];
const ARCTIC_REPORT: [&str; 4] = ["jmk", "ksp", "rms", "slt"];
/// Reading length per speaker, in seconds of source audio.
const READING_SECONDS: usize = 180;

fn assets() -> Option<PathBuf> {
    std::env::var_os("MOPE_VOICE_ASSETS").map(PathBuf::from)
}
fn model_path() -> Option<PathBuf> {
    std::env::var_os("MOPE_SENSEVOICE_MODEL").map(PathBuf::from)
}
fn wav(path: &Path) -> Vec<f32> {
    let mut w = hound::WavReader::open(path).expect("local evaluation WAV must open");
    assert_eq!(w.spec().sample_rate, 16000);
    assert_eq!(w.spec().channels, 1);
    assert_eq!(w.spec().bits_per_sample, 16);
    w.samples::<i16>()
        .map(|v| v.unwrap() as f32 / 32768.)
        .collect()
}
/// Stand-in for the T3 gate: -50 dBFS RMS, as in the production default.
fn gate(block: &Block) -> bool {
    block.samples.iter().map(|x| x * x).sum::<f32>() / 256. > 10_f32.powf(-50. / 10.)
}
fn blocks(audio: &[f32]) -> impl Iterator<Item = Block> + '_ {
    (0..audio.len() / 256).map(move |i| Block {
        start: (i * 256) as u64,
        samples: std::array::from_fn(|j| audio[i * 256 + j]),
    })
}

/// Classifier answers in call order.
type Answers = Vec<Result<model::Tags, ()>>;

/// Records every classifier answer, in call order, while passing it through.
struct Record {
    inner: SenseVoice,
    out: Arc<Mutex<Answers>>,
}
impl model::Classifier for Record {
    fn predict(&mut self, samples: &[f32]) -> Result<model::Tags, ()> {
        let r = self.inner.predict(samples);
        self.out.lock().unwrap().push(r);
        r
    }
}
/// Answers from a recording, in the same call order.
struct Replay(VecDeque<Result<model::Tags, ()>>);
impl model::Classifier for Replay {
    fn predict(&mut self, _: &[f32]) -> Result<model::Tags, ()> {
        self.0.pop_front().unwrap_or(Err(()))
    }
}

/// Streams a whole source through production logic with real inference, recording answers.
fn record_stream(path: &Path, audio: &[f32]) -> Answers {
    let out = Arc::new(Mutex::new(Vec::new()));
    let mut e = Emotion {
        classifier: Some(Box::new(Record {
            inner: SenseVoice::load(path).expect("model must load"),
            out: Arc::clone(&out),
        })),
        ..Emotion::default()
    };
    e.budget.unthrottled = true;
    for b in blocks(audio) {
        let speech = gate(&b);
        e.process(&b, speech);
    }
    drop(e);
    Arc::try_unwrap(out).unwrap().into_inner().unwrap()
}

/// Mood changes and mood seconds from a replay. `answers` None means basic mode.
#[derive(Default, Clone, Copy)]
struct Stream {
    changes: usize,
    seconds: f64,
}
fn replay(audio: &[f32], answers: Option<&[Result<model::Tags, ()>]>, params: Params) -> Stream {
    let mut e = Emotion {
        params,
        ..Emotion::default()
    };
    e.budget.unthrottled = true;
    if let Some(a) = answers {
        e.classifier = Some(Box::new(Replay(a.iter().copied().collect())));
    }
    e.tune(&Tune::default());
    let mut last = Mood::Neutral;
    let mut out = Stream::default();
    for b in blocks(audio) {
        let speech = gate(&b);
        let o = e.process(&b, speech).expect("output every block");
        if o.mood != last {
            out.changes += 1;
            last = o.mood;
        }
    }
    out.seconds = audio.len() as f64 / 16000.;
    out
}

/// Concatenated neutral ARCTIC sentences for one speaker, looped to `seconds`.
fn reading(root: &Path, speaker: &str, seconds: usize) -> Vec<f32> {
    let mut paths: Vec<_> = std::fs::read_dir(root.join("arctic"))
        .expect("ARCTIC directory required")
        .map(|p| p.unwrap().path())
        .filter(|p| {
            p.extension().is_some_and(|x| x == "wav")
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(&format!("{speaker}-")))
        })
        .collect();
    paths.sort();
    let source: Vec<f32> = paths.iter().flat_map(|p| wav(p)).collect();
    assert!(!source.is_empty(), "no ARCTIC sentences for {speaker}");
    (0..seconds * 16000)
        .map(|i| source[i % source.len()])
        .collect()
}

#[derive(Deserialize)]
struct Label {
    id: String,
    spk: String,
    emo: serde_json::Value,
}
/// One labelled clip: first three seconds of features and the model's answers.
struct Clip {
    speaker: String,
    label: usize,
    /// loud, pitch, high, then ln(p) for H, S, A, N, U.
    x: [f32; 8],
    seconds: f64,
    laugh: bool,
}
fn label(v: &serde_json::Value) -> Option<usize> {
    match v.as_str() {
        Some("NEU") => Some(0),
        Some("HAP") => Some(1),
        Some("ANG") => Some(2),
        Some("SAD") => Some(3),
        Some("SUR") => Some(4),
        _ => match v.as_u64() {
            Some(4) => Some(0),
            Some(3) => Some(1),
            Some(0) => Some(2),
            Some(5) => Some(3),
            Some(6) => Some(4),
            _ => None,
        },
    }
}
fn class(m: Mood) -> usize {
    match m {
        Mood::Neutral => 0,
        Mood::Happy | Mood::Hype => 1,
        Mood::Angry => 2,
        Mood::Sad => 3,
        Mood::Surprised => 4,
    }
}
fn shuffle(order: &mut [usize], seed: u64) {
    let mut r = seed + 1;
    for i in (1..order.len()).rev() {
        r = r.wrapping_mul(6364136223846793005).wrapping_add(1);
        order.swap(i, (r >> 32) as usize % (i + 1));
    }
}
/// Speaker split for choosing thresholds (tune) or reporting (report).
fn tune_speaker(spk: &str) -> bool {
    spk.bytes()
        .fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32))
        % 2
        == 0
}

/// Labelled CREMA-D and MELD clips, recorded across four workers with their own models.
fn record_clips(root: &Path, path: &Path) -> [Vec<Clip>; 2] {
    let labels: Vec<Label> =
        serde_json::from_reader(std::fs::File::open(root.join("emo/meta.json")).unwrap()).unwrap();
    let mut counts = BTreeMap::new();
    for l in &labels {
        if label(&l.emo).is_some() {
            *counts.entry(l.spk.clone()).or_insert(0) += 1;
        }
    }
    let mut jobs = Vec::new();
    for l in &labels {
        let Some(class) = label(&l.emo) else {
            continue;
        };
        if counts[&l.spk] < 15 {
            continue;
        }
        let p = root.join("emo").join(format!("{}.wav", l.id));
        if p.is_file() {
            jobs.push((usize::from(l.id.starts_with('m')), class, l.spk.clone(), p));
        }
    }
    let workers = 4;
    let results: Vec<Option<Clip>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers)
            .map(|w| {
                let jobs = &jobs;
                s.spawn(move || {
                    let mut m = SenseVoice::load(path).expect("model must load");
                    jobs.iter()
                        .enumerate()
                        .filter(|(i, _)| i % workers == w)
                        .map(|(i, (_, class, spk, p))| {
                            let mut x = wav(p);
                            if x.len() < 6400 {
                                return (i, None);
                            }
                            x.truncate(48000);
                            let Some(pros) = features::prosody(&x) else {
                                return (i, None);
                            };
                            let Ok(tags) = m.predict(&x) else {
                                return (i, None);
                            };
                            let mut f = [0.; 8];
                            f[..3].copy_from_slice(&pros);
                            f[3..].copy_from_slice(&tags.log_emotion);
                            (
                                i,
                                Some(Clip {
                                    speaker: spk.clone(),
                                    label: *class,
                                    x: f,
                                    seconds: x.len() as f64 / 16000.,
                                    laugh: tags.laughter > 0.5,
                                }),
                            )
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut out: Vec<Option<Clip>> = (0..jobs.len()).map(|_| None).collect();
        for h in handles {
            for (i, c) in h.join().unwrap() {
                out[i] = c;
            }
        }
        out
    });
    let mut sets: [Vec<Clip>; 2] = Default::default();
    for ((set, _, _, _), clip) in jobs.iter().zip(results) {
        if let Some(c) = clip {
            sets[*set].push(c);
        }
    }
    sets
}

/// Clip-level scores over ten clip orders. Streaming guards are not part of this table.
#[derive(Default, Clone, Copy, Debug)]
struct ClipScores {
    balanced: f64,
    names: f64,
    precision: f64,
    neutral_stays: f64,
    basic_high: f64,
    basic_low: f64,
    basic_neutral: f64,
    laugh: f64,
}
fn clip_scores(
    clips: &[&Clip],
    classes: usize,
    tune: &Tune,
    params: &Params,
    split: Option<bool>,
) -> ClipScores {
    let mut stats = ClipScores::default();
    for seed in 0..10 {
        let mut order: Vec<_> = (0..clips.len()).collect();
        shuffle(&mut order, seed);
        let mut speakers: BTreeMap<&str, Baseline> = BTreeMap::new();
        let mut matrix = [[0usize; 5]; 5];
        let (mut high, mut high_n, mut low, mut low_n, mut neutral, mut neutral_n) =
            (0, 0, 0, 0, 0, 0);
        let mut n_eval = 0;
        for i in order {
            let c = clips[i];
            let b = speakers.entry(&c.speaker).or_default();
            if let Some(z) = b.z(c.x, &params.floor) {
                let pr: [f32; 5] = std::array::from_fn(|i| c.x[3 + i].exp());
                if split.is_none_or(|s| tune_speaker(&c.speaker) == s) {
                    n_eval += 1;
                    let ready = Ready {
                        angry: true,
                        sad: true,
                        surprise: true,
                        basic: true,
                    };
                    let mood = rules::choose(z, &pr, Mode::Model, tune, ready, params);
                    matrix[c.label][class(mood)] += 1;
                    let hype = rules::scores(z, Mode::Basic).0 > 1.;
                    if c.label == 1 || c.label == 2 {
                        high_n += 1;
                        high += usize::from(hype);
                    }
                    if c.label == 0 || c.label == 3 {
                        low_n += 1;
                        low += usize::from(hype);
                    }
                    if c.label == 0 {
                        neutral_n += 1;
                        neutral += usize::from(hype);
                    }
                }
            }
            b.push(c.x, c.seconds);
        }
        if n_eval == 0 {
            continue;
        }
        let n: usize = matrix.iter().flatten().sum();
        let named: usize = matrix.iter().map(|r| r[1..].iter().sum::<usize>()).sum();
        let correct: usize = (1..classes).map(|i| matrix[i][i]).sum();
        stats.balanced += (0..classes)
            .map(|c| matrix[c][c] as f64 / matrix[c].iter().sum::<usize>().max(1) as f64)
            .sum::<f64>()
            / classes as f64;
        stats.names += named as f64 / n.max(1) as f64;
        stats.precision += correct as f64 / named.max(1) as f64;
        stats.neutral_stays += matrix[0][0] as f64 / matrix[0].iter().sum::<usize>().max(1) as f64;
        stats.basic_high += high as f64 / high_n.max(1) as f64;
        stats.basic_low += low as f64 / low_n.max(1) as f64;
        stats.basic_neutral += neutral as f64 / neutral_n.max(1) as f64;
    }
    stats.balanced /= 10.;
    stats.names /= 10.;
    stats.precision /= 10.;
    stats.neutral_stays /= 10.;
    stats.basic_high /= 10.;
    stats.basic_low /= 10.;
    stats.basic_neutral /= 10.;
    stats.laugh = clips.iter().filter(|c| c.laugh).count() as f64 / clips.len().max(1) as f64;
    stats
}

fn quantiles(mut v: Vec<f32>) -> String {
    if v.is_empty() {
        return "n=0".into();
    }
    v.sort_unstable_by(f32::total_cmp);
    let at = |p: f32| v[((v.len() - 1) as f32 * p).round() as usize];
    format!(
        "n={} p10={:.3} p50={:.3} p90={:.3} p95={:.3} p99={:.3}",
        v.len(),
        at(0.1),
        at(0.5),
        at(0.9),
        at(0.95),
        at(0.99)
    )
}

#[test]
#[ignore = "local CREMA-D and MELD, external model; tools/voice-eval.sh --full"]
fn corpus() {
    let (Some(root), Some(path)) = (assets(), model_path()) else {
        eprintln!("SKIP corpus: MOPE_VOICE_ASSETS and MOPE_SENSEVOICE_MODEL required");
        return;
    };
    assert!(budget::lower_priority());
    let sets = record_clips(&root, &path);
    let tune = Tune::default();
    let params = Params::default();
    for (name, clips, classes) in [("acted", &sets[0], 4), ("conversational", &sets[1], 5)] {
        assert!(!clips.is_empty());
        let all: Vec<&Clip> = clips.iter().collect();
        let report = clip_scores(&all, classes, &tune, &params, Some(false));
        let tuned = clip_scores(&all, classes, &tune, &params, Some(true));
        eprintln!("{name} report speakers: {report:?}");
        eprintln!("{name} tune speakers: {tuned:?}");
        assert!(report.laugh <= 0.02, "laughter on speech clips above 2%");
        if name == "acted" {
            assert!(report.balanced >= 0.45, "acted balanced accuracy below .45");
            assert!(
                report.neutral_stays >= 0.88,
                "acted neutral stays below .88"
            );
            assert!(
                report.basic_high >= 0.20,
                "basic hype on angry or happy below 20%"
            );
            assert!(
                report.basic_low <= 0.03,
                "basic hype on neutral or sad above 3%"
            );
        } else {
            assert!(
                report.basic_neutral <= 0.10,
                "basic hype on conversational neutral above 10%"
            );
        }
    }
}

/// Experiment grid. Only aggregates are printed.
#[test]
#[ignore = "record and replay the local corpus under a grid of rule settings; tools/voice-eval.sh --full"]
fn grid_experiment() {
    let (Some(root), Some(path)) = (assets(), model_path()) else {
        eprintln!("SKIP grid: MOPE_VOICE_ASSETS and MOPE_SENSEVOICE_MODEL required");
        return;
    };
    assert!(budget::lower_priority());
    let sets = record_clips(&root, &path);
    eprintln!(
        "recorded clips: acted={} conversational={}",
        sets[0].len(),
        sets[1].len()
    );
    let names = ["H", "S", "A", "N", "U"];
    let idx = [
        (0usize, "happy"),
        (1, "sad"),
        (2, "angry"),
        (4, "surprised"),
    ];
    for (set, title) in [(0usize, "acted"), (1, "conversational")] {
        for (k, emo) in idx {
            let (mut neu, mut hit) = (Vec::new(), Vec::new());
            for c in sets[set].iter().filter(|c| tune_speaker(&c.speaker)) {
                let p = c.x[3 + k].exp();
                if c.label == 0 {
                    neu.push(p);
                } else if class_emotion(c.label) == Some(k) {
                    hit.push(p);
                }
            }
            eprintln!("{title} tune p{}: neutral {}", names[k], quantiles(neu));
            eprintln!("{title} tune p{}: {emo} {}", names[k], quantiles(hit));
        }
    }
    let recorded: Vec<(&str, Vec<f32>, Answers)> = std::thread::scope(|s| {
        let handles: Vec<_> = ARCTIC_TUNE
            .iter()
            .chain(&ARCTIC_REPORT)
            .map(|spk| {
                let (root, path) = (&root, &path);
                s.spawn(move || {
                    let audio = reading(root, spk, READING_SECONDS);
                    let answers = record_stream(path, &audio);
                    (*spk, audio, answers)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (k, _) in idx {
        let mut neu = Vec::new();
        for (spk, _, answers) in &recorded {
            if ARCTIC_TUNE.contains(spk) {
                neu.extend(answers.iter().flatten().map(|a| a.log_emotion[k].exp()));
            }
        }
        eprintln!(
            "arctic tune p{}: neutral reading {}",
            names[k],
            quantiles(neu)
        );
    }
    let variants = variants();
    for (name, params) in &variants {
        let row = evaluate(name, params, &sets, &recorded);
        eprintln!("{row}");
    }
}

/// Settings for the report: the shipped rules and the rules they replaced, plus each change alone.
fn variants() -> Vec<(String, Params)> {
    let shipped = Params::default();
    let original_floor = [1., 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5];
    vec![
        ("shipped".to_string(), shipped),
        (
            "absolute floors only".into(),
            Params {
                floor: original_floor,
                ..shipped
            },
        ),
        (
            "sd floors only".into(),
            Params {
                p_min: [0.; 5],
                ..shipped
            },
        ),
        (
            "original rules".into(),
            Params {
                floor: original_floor,
                p_min: [0.; 5],
                basic_run: 1,
            },
        ),
    ]
}

/// One row: clip scores on report and tune speakers, streaming changes per minute.
fn evaluate(
    name: &str,
    params: &Params,
    sets: &[Vec<Clip>; 2],
    recorded: &[(&str, Vec<f32>, Answers)],
) -> String {
    let tune = Tune::default();
    let acted: Vec<&Clip> = sets[0].iter().collect();
    let conv: Vec<&Clip> = sets[1].iter().collect();
    let a_report = clip_scores(&acted, 4, &tune, params, Some(false));
    let a_tune = clip_scores(&acted, 4, &tune, params, Some(true));
    let c_report = clip_scores(&conv, 5, &tune, params, Some(false));
    let c_tune = clip_scores(&conv, 5, &tune, params, Some(true));
    let streams: Vec<(&str, Stream, Stream)> = std::thread::scope(|s| {
        let handles: Vec<_> = recorded
            .iter()
            .map(|(spk, audio, answers)| {
                s.spawn(move || {
                    (
                        *spk,
                        replay(audio, Some(answers), *params),
                        replay(audio, None, *params),
                    )
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let per_min = |st: &Stream| st.changes as f64 / (st.seconds / 60.);
    let rate = |tuned: bool, model: bool| -> (f64, f64) {
        let v: Vec<f64> = streams
            .iter()
            .filter(|(spk, _, _)| ARCTIC_TUNE.contains(spk) == tuned)
            .map(|(_, m, b)| per_min(if model { m } else { b }))
            .collect();
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        let max = v.iter().copied().fold(0., f64::max);
        (mean, max)
    };
    let (mr_mean, mr_max) = rate(false, true);
    let (mt_mean, _) = rate(true, true);
    let (br_mean, br_max) = rate(false, false);
    let per: Vec<String> = streams
        .iter()
        .map(|(spk, m, b)| {
            format!(
                "{spk}:{}{:.2}/{:.2}",
                if ARCTIC_TUNE.contains(spk) {
                    "tune "
                } else {
                    ""
                },
                per_min(m),
                per_min(b)
            )
        })
        .collect();
    format!(
        "VARIANT {name}\n  per speaker model/basic per min: {}\n  stream/min report: model mean={mr_mean:.2} max={mr_max:.2}; basic mean={br_mean:.2} max={br_max:.2}; model tune mean={mt_mean:.2}\n  acted report: balanced={:.3} neutral_stays={:.3} precision={:.3} names={:.3}; acted tune: balanced={:.3}\n  conv report: precision={:.3} neutral_stays={:.3} names={:.3}; conv tune: precision={:.3}\n  basic report: acted hype high={:.3} low={:.3} conv neutral={:.3}; laugh clips acted={:.3} conv={:.3}",
        per.join("  "),
        a_report.balanced,
        a_report.neutral_stays,
        a_report.precision,
        a_report.names,
        a_tune.balanced,
        c_report.precision,
        c_report.neutral_stays,
        c_report.names,
        c_tune.precision,
        a_report.basic_high,
        a_report.basic_low,
        c_report.basic_neutral,
        a_report.laugh,
        c_report.laugh,
    )
}

/// Which emotion index in H, S, A, N, U a label expresses, if any.
fn class_emotion(label: usize) -> Option<usize> {
    match label {
        1 => Some(0),
        3 => Some(1),
        2 => Some(2),
        4 => Some(4),
        _ => None,
    }
}

#[cfg(unix)]
fn cpu_seconds() -> f64 {
    // SAFETY: valid zero-initialised OS output; process CPU includes the RTen worker.
    unsafe {
        let mut t = std::mem::zeroed();
        assert_eq!(
            libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t),
            0
        );
        t.tv_sec as f64 + t.tv_nsec as f64 / 1e9
    }
}
#[cfg(windows)]
fn cpu_seconds() -> f64 {
    use windows::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentProcess, GetProcessTimes},
    };
    // SAFETY: all four output pointers are valid and the pseudo-handle is current process.
    unsafe {
        let (mut c, mut e, mut k, mut u) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).unwrap();
        let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
        (ticks(k) + ticks(u)) as f64 / 1e7
    }
}

#[test]
#[ignore = "throttled reading of about three minutes per report speaker, silence and CPU share; tools/voice-eval.sh --full"]
fn neutral_reading_silence_and_cpu() {
    let Some(root) = assets() else {
        eprintln!("SKIP reading: MOPE_VOICE_ASSETS required");
        return;
    };
    let model = model_path();
    for use_model in [false, true] {
        if use_model && model.is_none() {
            eprintln!("SKIP model reading: MOPE_SENSEVOICE_MODEL required");
            continue;
        }
        let model = use_model.then(|| model.clone().unwrap());
        // Each speaker has its own emotion instance on its own thread; the throttle is real.
        let wall = Instant::now();
        let cpu = cpu_seconds();
        let results: Vec<(&str, usize, Mode)> = std::thread::scope(|s| {
            let handles: Vec<_> = ARCTIC_REPORT
                .iter()
                .map(|spk| {
                    let (root, model) = (&root, model.as_deref());
                    s.spawn(move || {
                        let audio = reading(root, spk, READING_SECONDS);
                        let (mut e, fault) = Emotion::new(model);
                        assert_eq!(fault, None);
                        let (mut changes, mut last) = (0, Mood::Neutral);
                        for b in blocks(&audio) {
                            let speech = gate(&b);
                            let o = e.process(&b, speech).unwrap();
                            if o.mood != last {
                                changes += 1;
                                last = o.mood;
                            }
                        }
                        (*spk, changes, e.mode())
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let elapsed = wall.elapsed().as_secs_f64();
        let share = (cpu_seconds() - cpu) / elapsed / ARCTIC_REPORT.len() as f64;
        let minutes = READING_SECONDS as f64 / 60.;
        for (spk, changes, mode) in results {
            let per_minute = changes as f64 / minutes;
            eprintln!(
                "neutral reading mode={mode:?} speaker={spk}: changes={changes} per_minute={per_minute:.2}"
            );
            assert!(per_minute <= 2., "mood changes above 2 a minute");
        }
        eprintln!(
            "neutral reading mode={:?}: cpu_share_per_instance={share:.4} wall_seconds={elapsed:.1}",
            if use_model { Mode::Model } else { Mode::Basic }
        );
        assert!(share <= 0.20, "emotion CPU share exceeds budget");
    }
    // Real speech first, so the mood is active from the stream itself; then source-stamped
    // silence. Measures seconds of silence until neutral.
    for use_model in [false, true] {
        if use_model && model.is_none() {
            continue;
        }
        let model = use_model.then(|| model.clone().unwrap());
        let mut seconds = None;
        for spk in ARCTIC_REPORT {
            let audio = reading(&root, spk, READING_SECONDS);
            if let Some(t) = silence_return(model.as_deref(), &audio) {
                seconds = Some((spk, t));
                break;
            }
        }
        let (spk, t) = seconds.expect("no report speaker reached a non-neutral mood");
        eprintln!(
            "silence mode={:?} after speaker={spk}: neutral_after_seconds={t:.3}",
            if use_model { Mode::Model } else { Mode::Basic }
        );
        assert!(
            t <= 12.,
            "mood did not return to neutral within 12 s of silence"
        );
    }
}
/// Speech until the mood leaves neutral, then silence. None if the mood never leaves neutral.
fn silence_return(model: Option<&Path>, audio: &[f32]) -> Option<f64> {
    let (mut e, fault) = Emotion::new(model);
    assert_eq!(fault, None);
    e.budget.unthrottled = true;
    let mut next = 0;
    let mut active = false;
    for b in blocks(audio) {
        let speech = gate(&b);
        next = b.start + 256;
        if e.process(&b, speech).unwrap().mood != Mood::Neutral {
            active = true;
            break;
        }
    }
    if !active {
        return None;
    }
    for i in 0..(15 * 16000 / 256) as u64 {
        let block = Block {
            start: next + i * 256,
            samples: [0.; 256],
        };
        if e.process(&block, false).unwrap().mood == Mood::Neutral {
            return Some((i + 1) as f64 * 0.016);
        }
    }
    None
}
#[test]
#[ignore = "several seconds of real throttled inference; tools/voice-eval.sh"]
fn slow_inference_cpu() {
    let Some(path) = model_path() else {
        eprintln!("SKIP CPU: MOPE_SENSEVOICE_MODEL required");
        return;
    };
    assert!(budget::lower_priority());
    let mut m = SenseVoice::load(&path).unwrap();
    let x = tests::synthetic(48000);
    let mut b = Budget::default();
    // Deliberately >200 ms work tests debt even on a fast machine.
    let wall = Instant::now();
    let cpu = cpu_seconds();
    for _ in 0..5 {
        b.wait();
        let t = Instant::now();
        m.predict(&x).unwrap();
        while t.elapsed() < Duration::from_millis(220) {
            std::hint::spin_loop();
        }
        b.charge(t);
    }
    b.wait();
    let cpu = cpu_seconds() - cpu;
    let wall = wall.elapsed().as_secs_f64();
    eprintln!(
        "slow inference: runs=5 cpu_seconds={cpu:.3} wall_seconds={wall:.3} cpu_share={:.4}",
        cpu / wall
    );
    assert!(cpu / wall <= 0.20);
}
