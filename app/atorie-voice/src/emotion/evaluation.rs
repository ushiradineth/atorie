//! Opt-in local corpus measurements. No audio, labels, transcripts or model text
//! are written. Optional temporary caches contain only numeric features/probabilities.
//! Only aggregate measurements are printed.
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

/// Optional derived-number cache for simulated experiments only. Paced measurements disable it.
pub(super) fn cached_numbers<T: serde::Serialize + serde::de::DeserializeOwned>(
    prefix: &str,
    samples: &[f32],
    infer: impl FnOnce() -> Result<T, ()>,
) -> Option<Result<T, ()>> {
    use std::hash::{Hash, Hasher};
    let dir = std::env::var_os("ATORIE_VOICE_CACHE").map(PathBuf::from)?;
    assert!(
        dir.is_absolute()
            && (dir.starts_with(std::env::temp_dir()) || dir.starts_with("/private/tmp")),
        "cache must be in the temp directory"
    );
    std::fs::create_dir_all(&dir).unwrap();
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    samples.len().hash(&mut hash);
    for x in samples {
        x.to_bits().hash(&mut hash);
    }
    let file = dir.join(format!("{prefix}{:016x}.json", hash.finish()));
    if let Ok(bytes) = std::fs::read(&file) {
        return Some(Ok(serde_json::from_slice(&bytes).unwrap()));
    }
    let result = infer();
    if let Ok(ref tags) = result {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let temporary = file.with_extension(format!(
            "{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&temporary, serde_json::to_vec(tags).unwrap()).unwrap();
        std::fs::rename(temporary, file).unwrap();
    }
    Some(result)
}

/// Speakers used to choose thresholds. Reported numbers come from the other speakers.
const ARCTIC_TUNE: [&str; 3] = ["awb", "bdl", "clb"];
const ARCTIC_REPORT: [&str; 4] = ["jmk", "ksp", "rms", "slt"];
/// Reading length per speaker, in seconds of source audio. Each report speaker has only about
/// 74 to 82 s of unique speech; the reading loops it to 180 s, so later mood episodes largely
/// repeat earlier audio and the three minutes are not independent samples.
const READING_SECONDS: usize = 180;
/// Owner-approved calm-reading trade-off for earlier, more visible emotion.
/// Three minutes of looped speech resolves only .33 changes/minute.
const MOOD_CHANGES_MAX_MEAN: f64 = 4.0;
const MOOD_CHANGES_MAX_SPEAKER: f64 = 5.0;
/// Normal inference cost, and the cost of a PC twice as slow again (plan section 3).
const NORMAL_COST: Duration = Duration::from_millis(200);
const SLOW_COST: Duration = Duration::from_millis(500);

fn assets() -> Option<PathBuf> {
    std::env::var_os("ATORIE_VOICE_ASSETS").map(PathBuf::from)
}
fn model_path() -> Option<PathBuf> {
    std::env::var_os("ATORIE_SENSEVOICE_MODEL").map(PathBuf::from)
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
    sad_entries: usize,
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
            out.sad_entries += usize::from(o.mood == Mood::Sad);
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
            out.stream.sad_entries += usize::from(o.mood == Mood::Sad);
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
    emotional_names: f64,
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
    let basic_params = params.for_mode(Mode::Basic);
    for seed in 0..10 {
        let mut order: Vec<_> = (0..clips.len()).collect();
        shuffle(&mut order, seed);
        let mut speakers: BTreeMap<&str, Baseline> = BTreeMap::new();
        let mut basic_speakers: BTreeMap<&str, Baseline> = BTreeMap::new();
        let mut matrix = [[0usize; 5]; 5];
        let (mut high, mut high_n, mut low, mut low_n, mut neutral, mut neutral_n) =
            (0, 0, 0, 0, 0, 0);
        let mut n_eval = 0;
        for i in order {
            let c = clips[i];
            let b = speakers.entry(&c.speaker).or_default();
            let basic = basic_speakers.entry(&c.speaker).or_default();
            let mut basic_x = c.x;
            basic_x[3..].fill(0.);
            {
                let z = b.z(c.x, &params.floor, params.warmup);
                let pr: [f32; 5] = std::array::from_fn(|i| c.x[3 + i].exp());
                if split.is_none_or(|s| tune_speaker(&c.speaker) == s) {
                    n_eval += 1;
                    let ready = Ready {
                        angry: true,
                        sad: true,
                        surprise: true,
                        basic: true,
                    };
                    let mood = z.map_or(Mood::Neutral, |z| {
                        rules::choose(z, &pr, Mode::Model, tune, ready, params)
                    });
                    matrix[c.label][class(mood)] += 1;
                    let hype = basic
                        .z(basic_x, &basic_params.floor, basic_params.warmup)
                        .is_some_and(|z| rules::scores(z, Mode::Basic).0 > 1.);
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
            b.observe(c.x, c.seconds, params);
            basic.observe(basic_x, c.seconds, &basic_params);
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
        let emotional: usize = matrix[1..classes]
            .iter()
            .map(|r| r.iter().sum::<usize>())
            .sum();
        let emotional_named: usize = matrix[1..classes]
            .iter()
            .map(|r| r[1..].iter().sum::<usize>())
            .sum();
        stats.emotional_names += emotional_named as f64 / emotional.max(1) as f64;
        stats.precision += correct as f64 / named.max(1) as f64;
        stats.neutral_stays += matrix[0][0] as f64 / matrix[0].iter().sum::<usize>().max(1) as f64;
        stats.basic_high += high as f64 / high_n.max(1) as f64;
        stats.basic_low += low as f64 / low_n.max(1) as f64;
        stats.basic_neutral += neutral as f64 / neutral_n.max(1) as f64;
    }
    stats.balanced /= 10.;
    stats.names /= 10.;
    stats.emotional_names /= 10.;
    stats.precision /= 10.;
    stats.neutral_stays /= 10.;
    stats.basic_high /= 10.;
    stats.basic_low /= 10.;
    stats.basic_neutral /= 10.;
    stats.laugh = clips.iter().filter(|c| c.laugh).count() as f64 / clips.len().max(1) as f64;
    stats
}

#[test]
#[ignore = "local CREMA-D and MELD, external model; tools/voice-eval.sh --full"]
fn corpus() {
    let (Some(root), Some(path)) = (assets(), model_path()) else {
        eprintln!("SKIP corpus: ATORIE_VOICE_ASSETS and ATORIE_SENSEVOICE_MODEL required");
        return;
    };
    assert!(budget::lower_priority());
    let sets = record_clips(&root, &path);
    let tune = Tune::default();
    let params = Params::default();
    let mut failures = Vec::new();
    for (name, clips, classes) in [("acted", &sets[0], 4), ("conversational", &sets[1], 5)] {
        assert!(!clips.is_empty());
        let all: Vec<&Clip> = clips.iter().collect();
        let mut counts = [0usize; 5];
        for c in &all {
            if !tune_speaker(&c.speaker) {
                counts[c.label] += 1;
            }
        }
        eprintln!("{name} report class counts neutral/happy/angry/sad/surprised: {counts:?}");
        let before = clip_scores(&all, classes, &tune, &response::task_before(), Some(false));
        let report = clip_scores(&all, classes, &tune, &params, Some(false));
        eprintln!("{name} BEFORE report: {before:?}");
        eprintln!("{name} AFTER report: {report:?}");
        let checks = if name == "acted" {
            vec![
                // This branch introduced this gate at 45%, for earlier rules. The manager set it
                // to 33% after the recovery rules lowered coverage. 45% stays the target.
                (
                    report.emotional_names >= 0.33,
                    "acted emotional coverage below the 33% floor",
                ),
                (report.precision >= 0.70, "acted named precision below 70%"),
                (
                    report.neutral_stays >= 0.88,
                    "acted neutral retention below 88%",
                ),
                (report.balanced >= 0.45, "acted balanced accuracy below .45"),
                (
                    report.basic_high >= 0.20,
                    "basic acted high recall below 20%",
                ),
                (
                    report.basic_low <= 0.03,
                    "basic acted low triggers above 3%",
                ),
            ]
        } else {
            vec![
                (report.balanced >= 0.34, "MELD balanced accuracy below .34"),
                (
                    report.basic_neutral <= 0.10,
                    "basic MELD neutral triggers above 10%",
                ),
            ]
        };
        for (passed, message) in checks {
            if !passed {
                failures.push(message);
            }
        }
        if report.laugh > 0.02 {
            failures.push("laughter on speech above 2%");
        }
    }
    assert!(failures.is_empty(), "corpus target misses: {failures:?}");
}

/// Settings for the report: the shipped rules and the rules they replaced, plus each change alone.
fn variants() -> Vec<(String, Params, Tune)> {
    let old = previous_params();
    let quick = Params {
        warmup: 2,
        model_run: 1,
        smooth_seconds: 0.5,
        ..old
    };
    // Relative thresholds at .8 of their size.
    let eager = Tune {
        sense: 1.25,
        ..Tune::default()
    };
    vec![
        ("shipped".into(), Params::default(), Tune::default()),
        (
            "half-floors-calm".into(),
            Params {
                p_min: old.p_min.map(|p| p * 0.5),
                calm_baseline: true,
                calm_z: 1.5,
                ..quick
            },
            Tune::default(),
        ),
        (
            "responsive-calm".into(),
            Params {
                p_min: old.p_min.map(|p| p * 0.25),
                calm_baseline: true,
                calm_z: 1.5,
                ..quick
            },
            eager.clone(),
        ),
        ("before".into(), old, Tune::default()),
        (
            "responsive".into(),
            Params {
                p_min: old.p_min.map(|p| p * 0.25),
                ..quick
            },
            eager,
        ),
        (
            "calm-learning".into(),
            Params {
                calm_baseline: true,
                ..quick
            },
            Tune::default(),
        ),
    ]
}

/// Cached tuning experiments never score MELD or report speakers.
#[test]
#[ignore = "tune-only alternatives; tools/voice-eval.sh --grid"]
fn grid_experiment() {
    recovery_candidates();
    visibility_sweep();
    reading_candidates();
    prosody_rescue();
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
        eprintln!("SKIP reading: ATORIE_VOICE_ASSETS required");
        return;
    };
    assert!(
        std::env::var_os("ATORIE_VOICE_CACHE").is_none(),
        "paced CPU measurement must run without a cache"
    );
    let model = model_path();
    for use_model in [false, true] {
        if use_model && model.is_none() {
            eprintln!("SKIP model reading: ATORIE_SENSEVOICE_MODEL required");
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
                "paced reading mode={mode:?} speaker={spk}: changes={} per_minute={:.2} sad_per_minute={:.2} runs={} max_run_ms={} worst_lag_ms={}",
                p.stream.changes,
                p.stream.per_minute(),
                p.stream.sad_entries as f64 / (p.stream.seconds / 60.),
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
        eprintln!("SKIP silence: ATORIE_VOICE_ASSETS required");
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
        eprintln!("SKIP laughter stream: ATORIE_VOICE_ASSETS and ATORIE_SENSEVOICE_MODEL required");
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

fn visibility_sweep() {
    let sets = record_clips(&assets().unwrap(), &model_path().unwrap());
    let acted: Vec<_> = sets[0].iter().collect();
    for floor in [0.5, 0.75, 1.] {
        for probability in [0.1, 0.25, 0.5, 0.75, 1.] {
            for sense in [1., 1.25, 1.65] {
                for calm_baseline in [false, true] {
                    let mut p = Params {
                        warmup: 2,
                        model_run: 1,
                        smooth_seconds: 0.5,
                        calm_baseline,
                        calm_z: 1.5,
                        neutral_min: Some(0.1),
                        absolute_min: Params::default().absolute_min,
                        ..previous_params()
                    };
                    for i in [3, 4, 5, 7] {
                        p.floor[i] = floor;
                    }
                    p.p_min = p.p_min.map(|v| v * probability);
                    let tune = Tune {
                        sense,
                        ..Tune::default()
                    };
                    let s = clip_scores(&acted, 4, &tune, &p, Some(true));
                    eprintln!(
                        "TUNE floor={floor} probability={probability} sense={sense} calm={calm_baseline}: coverage={:.3} precision={:.3} neutral={:.3} balanced={:.3}",
                        s.emotional_names, s.precision, s.neutral_stays, s.balanced
                    );
                }
            }
        }
    }
}

fn prosody_rescue() {
    let sets = record_clips(&assets().unwrap(), &model_path().unwrap());
    let clips: Vec<_> = sets[0]
        .iter()
        .filter(|c| tune_speaker(&c.speaker))
        .collect();
    let params = Params::default();
    let mut counts = [0usize; 4];
    for seed in 0..10 {
        let mut order: Vec<_> = (0..clips.len()).collect();
        shuffle(&mut order, seed);
        let mut speakers: BTreeMap<&str, Baseline> = BTreeMap::new();
        for i in order {
            let c = clips[i];
            let b = speakers.entry(&c.speaker).or_default();
            if let Some(z) = b.z(c.x, &params.floor, params.warmup) {
                let pr = std::array::from_fn(|i| c.x[3 + i].exp());
                let ready = Ready {
                    angry: true,
                    sad: true,
                    surprise: true,
                    basic: true,
                };
                if rules::choose(z, &pr, Mode::Model, &Tune::default(), ready, &params)
                    == Mood::Neutral
                    && rules::scores(z, Mode::Basic).0 > 1.5
                    && z[0] > 1.
                    && z[2] > 1.
                {
                    counts[c.label] += 1;
                }
            }
            b.observe(c.x, c.seconds, &params);
        }
    }
    let n = counts.iter().sum::<usize>();
    eprintln!(
        "PROSODY RESCUE tune over ten orders: eligible={n} happy={} neutral={} angry={} sad={} happy_precision={:.3}",
        counts[1],
        counts[0],
        counts[2],
        counts[3],
        counts[1] as f64 / n.max(1) as f64
    );
}

fn previous_params() -> Params {
    Params {
        floor: [1., 0.5, 0.5, 1., 1., 1., 0.5, 1.],
        p_min: [0.04, 0.1, 0.03, 0., 0.04],
        basic_run: 3,
        smooth_seconds: 1.5,
        model_run: 2,
        warmup: 5,
        calm_baseline: false,
        calm_z: 0.75,
        learn_windows: 10,
        expressive_weight: 0.1,
        neutral_min: None,
        absolute_min: None,
        happy_rescue: false,
    }
}

mod response;

fn reading_candidates() {
    let root = assets().unwrap();
    let path = model_path().unwrap();
    for (name, params, tune) in variants() {
        let mut rates = Vec::new();
        for speaker in ARCTIC_TUNE {
            let audio = reading(&root, speaker, READING_SECONDS);
            rates.push(replay(&audio, Some(&path), params, &tune, NORMAL_COST).per_minute());
        }
        eprintln!(
            "READING TUNE {name}: mean={:.3} max={:.3} per_speaker={rates:?}",
            rates.iter().sum::<f64>() / rates.len() as f64,
            rates.iter().copied().fold(0., f64::max)
        );
    }
}

fn recovery_candidates() {
    let sets = record_clips(&assets().unwrap(), &model_path().unwrap());
    let acted: Vec<_> = sets[0].iter().collect();
    for learn_windows in [6, 10, 16] {
        for expressive_weight in [0.01, 0.1, 0.2] {
            let params = Params {
                learn_windows,
                expressive_weight,
                ..Params::default()
            };
            let s = clip_scores(&acted, 4, &Tune::default(), &params, Some(true));
            eprintln!(
                "RECOVERY TUNE windows={learn_windows} weight={expressive_weight}: coverage={:.3} precision={:.3} neutral={:.3} balanced={:.3}",
                s.emotional_names, s.precision, s.neutral_stays, s.balanced
            );
        }
    }
}
