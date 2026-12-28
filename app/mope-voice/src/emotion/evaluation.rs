//! Opt-in local corpus measurements. No recordings, labels, features or model text
//! are written. Only aggregate derived measurements are printed.
//!
//! Clip-level scores come from recorded classifier answers. Streaming numbers come from
//! `Emotion::process` itself, with the real model, on the audio-time schedule at a fixed
//! simulated run cost, so the cadence is the same on every machine. `reading_paced` runs in
//! real time with the live cost and measures CPU share.
use super::*;
use rules::{Params, Ready};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::{Duration, Instant},
};

/// Speakers used to choose thresholds. Reported numbers come from the other speakers.
const ARCTIC_TUNE: [&str; 3] = ["awb", "bdl", "clb"];
const ARCTIC_REPORT: [&str; 4] = ["jmk", "ksp", "rms", "slt"];
/// Reading length per speaker, in seconds of source audio. Each report speaker has only about
/// 74 to 82 s of unique speech; the reading loops it to 180 s, so later mood episodes largely
/// repeat earlier audio and the three minutes are not independent samples.
const READING_SECONDS: usize = 180;
/// Paced regression guard for neutral reading (voice.md section 8). RELAXED from the original
/// target of 2 changes a minute: the owner decided to keep the current rules and this gate.
/// Measured means over the four report speakers, live real time: 2.17 (fails 2.0), 1.83, 1.92.
/// The mean must be at most 2.5 and no speaker above 3. Three minutes per speaker resolves .33 a
/// minute, and the audio repeats, so a per-speaker gate near 2 measures jitter, not calm.
const MOOD_CHANGES_MAX_MEAN: f64 = 2.5;
const MOOD_CHANGES_MAX_SPEAKER: f64 = 3.0;
/// Normal inference cost, and the cost of a PC twice as slow again (plan section 3).
const NORMAL_COST: Duration = Duration::from_millis(200);
const SLOW_COST: Duration = Duration::from_millis(500);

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

/// Mood changes and run statistics from one stream.
#[derive(Default, Clone, Copy)]
struct Stream {
    changes: usize,
    seconds: f64,
    runs: u64,
    max_run: Duration,
}
impl Stream {
    fn per_minute(&self) -> f64 {
        self.changes as f64 / (self.seconds / 60.)
    }
}
/// Streams audio through production logic on the simulated schedule. `model` None is basic mode.
fn replay(
    audio: &[f32],
    model: Option<&Path>,
    params: Params,
    tune: &Tune,
    cost: Duration,
) -> Stream {
    let (e, fault) = Emotion::new(model);
    assert_eq!(fault, None);
    let mut e = e.simulated(cost);
    e.params = params;
    e.tune(tune);
    let mut last = Mood::Neutral;
    let mut out = Stream::default();
    for b in blocks(audio) {
        let o = e.process(&b, gate(&b)).expect("output every block");
        if o.mood != last {
            out.changes += 1;
            last = o.mood;
        }
    }
    out.seconds = audio.len() as f64 / 16000.;
    out.runs = e.runs;
    out.max_run = e.max_run;
    out
}

/// Real time: each block is handed to the emotion worker at its due time, with the live cost.
#[derive(Default)]
struct Paced {
    stream: Stream,
    worst_lag: Duration,
}
fn reading_paced(root: &Path, speaker: &str, model: Option<&Path>) -> Paced {
    let audio = reading(root, speaker, READING_SECONDS);
    let (mut e, fault) = Emotion::new(model);
    assert_eq!(fault, None);
    let t0 = Instant::now();
    let mut out = Paced::default();
    let mut last = Mood::Neutral;
    for (i, b) in blocks(&audio).enumerate() {
        let due = t0 + Duration::from_micros(i as u64 * 16_000);
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        }
        out.worst_lag = out
            .worst_lag
            .max(Instant::now().saturating_duration_since(due));
        let o = e.process(&b, gate(&b)).unwrap();
        if o.mood != last {
            out.stream.changes += 1;
            last = o.mood;
        }
    }
    out.stream.seconds = audio.len() as f64 / 16000.;
    out.stream.runs = e.runs;
    out.stream.max_run = e.max_run;
    out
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

/// Settings for the report: the shipped rules and the rules they replaced, plus each change alone.
fn variants() -> Vec<(String, Params, Tune)> {
    let shipped = Params::default();
    let standard = Tune::default();
    let original_floor = [1., 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5];
    vec![
        // Shipped rules: basic hype needs three windows (Params::default).
        (
            "shipped (basic three windows)".to_string(),
            shipped,
            standard.clone(),
        ),
        // The two-window basic setting, as documented in voice.md section 5.
        (
            "basic two windows".into(),
            Params {
                basic_run: 2,
                ..shipped
            },
            standard.clone(),
        ),
        // A longer mood hold, set as the user's Hold value. Applies to model and basic replays.
        (
            "hold 6 s (Tune.hold)".into(),
            shipped,
            Tune {
                hold: 6.,
                ..standard.clone()
            },
        ),
        (
            "absolute floors only".into(),
            Params {
                floor: original_floor,
                ..shipped
            },
            standard.clone(),
        ),
        (
            "sd floors only".into(),
            Params {
                p_min: [0.; 5],
                ..shipped
            },
            standard.clone(),
        ),
        (
            "original rules".into(),
            Params {
                floor: original_floor,
                p_min: [0.; 5],
                basic_run: 1,
            },
            standard,
        ),
    ]
}

/// Experiment grid. Only aggregates are printed.
#[test]
#[ignore = "replay the local corpus under alternative rule settings; tools/voice-eval.sh --grid"]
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
                } else if c.label == class_index(emo) {
                    hit.push(p);
                }
            }
            eprintln!("{title} tune p{}: neutral {}", names[k], quantiles(neu));
            eprintln!("{title} tune p{}: {emo} {}", names[k], quantiles(hit));
        }
    }
    // MOPE_VOICE_VARIANT=<text> runs only the variants whose name contains the text.
    let only = std::env::var("MOPE_VOICE_VARIANT").ok();
    for (name, params, tune) in variants() {
        if only.as_deref().is_some_and(|f| !name.contains(f)) {
            continue;
        }
        for cost in [NORMAL_COST, SLOW_COST] {
            eprintln!(
                "{}",
                evaluate(&name, &params, &tune, cost, &sets, &root, path.as_path())
            );
        }
    }
}
/// Label index for a named emotion in the clip table.
fn class_index(name: &str) -> usize {
    match name {
        "happy" => 1,
        "sad" => 3,
        "angry" => 2,
        "surprised" => 4,
        _ => usize::MAX,
    }
}

/// One row: clip scores on report and tune speakers, and streaming changes per minute.
fn evaluate(
    name: &str,
    params: &Params,
    replay_tune: &Tune,
    cost: Duration,
    sets: &[Vec<Clip>; 2],
    root: &Path,
    model: &Path,
) -> String {
    // Clip scores use the default Tune: they do not run hold or the streaming guards.
    let tune = Tune::default();
    let acted: Vec<&Clip> = sets[0].iter().collect();
    let conv: Vec<&Clip> = sets[1].iter().collect();
    let a_report = clip_scores(&acted, 4, &tune, params, Some(false));
    let a_tune = clip_scores(&acted, 4, &tune, params, Some(true));
    let c_report = clip_scores(&conv, 5, &tune, params, Some(false));
    let c_tune = clip_scores(&conv, 5, &tune, params, Some(true));
    let speakers: Vec<&str> = ARCTIC_TUNE.iter().chain(&ARCTIC_REPORT).copied().collect();
    let streams: Vec<(&str, Stream, Stream)> = std::thread::scope(|s| {
        let handles: Vec<_> = speakers
            .iter()
            .map(|spk| {
                s.spawn(move || {
                    let audio = reading(root, spk, READING_SECONDS);
                    (
                        *spk,
                        replay(&audio, Some(model), *params, replay_tune, cost),
                        replay(&audio, None, *params, replay_tune, cost),
                    )
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let rate = |tuned: bool, model: bool| -> (f64, f64) {
        let v: Vec<f64> = streams
            .iter()
            .filter(|(spk, _, _)| ARCTIC_TUNE.contains(spk) == tuned)
            .map(|(_, m, b)| {
                if model {
                    m.per_minute()
                } else {
                    b.per_minute()
                }
            })
            .collect();
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        let max = v.iter().copied().fold(0., f64::max);
        (mean, max)
    };
    let (mr_mean, mr_max) = rate(false, true);
    let (mt_mean, mt_max) = rate(true, true);
    let (br_mean, br_max) = rate(false, false);
    let (bt_mean, bt_max) = rate(true, false);
    let per: Vec<String> = streams
        .iter()
        .map(|(spk, m, b)| format!("{spk}:{:.2}/{:.2}", m.per_minute(), b.per_minute()))
        .collect();
    let runs = streams.iter().map(|(_, m, _)| m.runs).sum::<u64>() / streams.len() as u64;
    format!(
        "VARIANT {name} at run cost {} ms\n  per speaker model/basic per min: {}\n  model analysed windows per speaker {runs}\n  report speakers per min: model mean={mr_mean:.2} max={mr_max:.2}; basic mean={br_mean:.2} max={br_max:.2}\n  tune speakers per min: model mean={mt_mean:.2} max={mt_max:.2}; basic mean={bt_mean:.2} max={bt_max:.2}\n  acted report: balanced={:.3} neutral_stays={:.3} precision={:.3} names={:.3}; acted tune: balanced={:.3}\n  conv report: precision={:.3} neutral_stays={:.3} names={:.3}; conv tune: precision={:.3}\n  basic report: acted hype high={:.3} low={:.3} conv neutral={:.3}; laugh clips acted={:.3} conv={:.3}",
        cost.as_millis(),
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
#[ignore = "real-time reading of three minutes per report speaker, live cost, CPU share; tools/voice-eval.sh --full"]
fn neutral_reading_and_cpu_paced() {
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
        let wall = Instant::now();
        let cpu = cpu_seconds();
        let results: Vec<(&str, Paced)> = std::thread::scope(|s| {
            let handles: Vec<_> = ARCTIC_REPORT
                .iter()
                .map(|spk| {
                    let (root, model) = (&root, model.as_deref());
                    s.spawn(move || (*spk, reading_paced(root, spk, model)))
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let elapsed = wall.elapsed().as_secs_f64();
        // One instance per report speaker; the process share is split evenly between them.
        let share = (cpu_seconds() - cpu) / elapsed / ARCTIC_REPORT.len() as f64;
        let mode = if use_model { Mode::Model } else { Mode::Basic };
        // Print everything first, so a failed threshold never hides another speaker's numbers.
        let mut failures = Vec::new();
        for (spk, p) in &results {
            eprintln!(
                "paced reading mode={mode:?} speaker={spk}: changes={} per_minute={:.2} runs={} max_run_ms={} worst_lag_ms={}",
                p.stream.changes,
                p.stream.per_minute(),
                p.stream.runs,
                p.stream.max_run.as_millis(),
                p.worst_lag.as_millis()
            );
            if p.stream.per_minute() > MOOD_CHANGES_MAX_SPEAKER {
                failures.push(format!(
                    "{spk}: mood changes above {MOOD_CHANGES_MAX_SPEAKER} a minute"
                ));
            }
            if p.worst_lag >= Duration::from_secs(1) {
                failures.push(format!("{spk}: analysis fell behind the audio"));
            }
        }
        eprintln!(
            "paced reading mode={mode:?}: cpu_share_per_instance={share:.4} wall_seconds={elapsed:.1}"
        );
        // Regression guard, relaxed from the original target of 2 a minute (see MOOD_CHANGES_MAX_MEAN):
        // mean over the report speakers, plus a per-speaker ceiling. Three minutes per speaker resolves
        // only .33 a minute and the audio repeats, so a tighter per-speaker gate measures jitter.
        let mean = results
            .iter()
            .map(|(_, p)| p.stream.per_minute())
            .sum::<f64>()
            / results.len() as f64;
        eprintln!("paced reading mode={mode:?}: mean_changes_per_minute={mean:.2}");
        if mean > MOOD_CHANGES_MAX_MEAN {
            failures.push(format!(
                "mean mood changes {mean:.2} above {MOOD_CHANGES_MAX_MEAN}"
            ));
        }
        if share > 0.20 {
            failures.push("emotion CPU share exceeds 20%".into());
        }
        assert!(failures.is_empty(), "paced reading: {failures:?}");
    }
}

/// Speech until the mood leaves neutral, then silence. None if the mood never leaves neutral.
fn silence_return(model: Option<&Path>, audio: &[f32]) -> Option<f64> {
    let (e, fault) = Emotion::new(model);
    assert_eq!(fault, None);
    let mut e = e.simulated(NORMAL_COST);
    let mut next = 0;
    let mut active = false;
    for b in blocks(audio) {
        next = b.start + 256;
        if e.process(&b, gate(&b)).unwrap().mood != Mood::Neutral {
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
#[ignore = "silence after real speech, normal cost; tools/voice-eval.sh --full"]
fn silence_returns_to_neutral() {
    let Some(root) = assets() else {
        eprintln!("SKIP silence: MOPE_VOICE_ASSETS required");
        return;
    };
    let model = model_path();
    for use_model in [false, true] {
        if use_model && model.is_none() {
            continue;
        }
        let model = use_model.then(|| model.clone().unwrap());
        let mut found = None;
        for spk in ARCTIC_REPORT {
            let audio = reading(&root, spk, READING_SECONDS);
            if let Some(t) = silence_return(model.as_deref(), &audio) {
                found = Some((spk, t));
                break;
            }
        }
        let (spk, t) = found.expect("no report speaker reached a non-neutral mood");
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

#[test]
#[ignore = "five-second ESC clips through the streaming path, normal cost; tools/voice-eval.sh --full"]
fn laughter_stream() {
    let (Some(root), Some(path)) = (assets(), model_path()) else {
        eprintln!("SKIP laughter stream: MOPE_VOICE_ASSETS and MOPE_SENSEVOICE_MODEL required");
        return;
    };
    let (e, fault) = Emotion::new(Some(&path));
    assert_eq!(fault, None);
    let mut e = e.simulated(NORMAL_COST);
    let mut at = 0u64;
    for kind in [
        "laughing",
        "keyboard_typing",
        "mouse_click",
        "breathing",
        "coughing",
    ] {
        let (mut yes, mut n) = (0, 0);
        for i in 0..30 {
            let p = root.join("esc").join(format!("{kind}-{i}.wav"));
            if !p.is_file() {
                continue;
            }
            let x = wav(&p);
            let mut flagged = false;
            // A one-block source gap separates clips, so no clip inherits another's state.
            at += 256;
            for samples in x.chunks(256) {
                let mut block = Block {
                    start: at,
                    samples: [0.; 256],
                };
                block.samples[..samples.len()].copy_from_slice(samples);
                at += 256;
                flagged |= e.process(&block, gate(&block)).unwrap().laugh;
            }
            yes += usize::from(flagged);
            n += 1;
        }
        let rate = yes as f64 / n.max(1) as f64;
        eprintln!("ESC streaming {kind}: flagged={yes} n={n} rate={rate:.4}");
        match kind {
            "laughing" => assert!(rate >= 0.70, "laughter recall target missed"),
            "keyboard_typing" | "mouse_click" => assert!(rate <= 0.02, "{kind} flagged above 2%"),
            "breathing" => assert!(rate <= 0.06, "breathing flagged above 6%"),
            _ => {}
        }
    }
}
