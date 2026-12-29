use super::*;

/// No transcript fields are retained. Sentences are concatenated in stable file order,
/// independently for each speaker and class, then looped in memory to the required length.
fn acted_streams(root: &Path, tuning: bool) -> Vec<[Vec<f32>; 4]> {
    let labels: Vec<Label> =
        serde_json::from_reader(std::fs::File::open(root.join("emo/meta.json")).unwrap()).unwrap();
    let mut groups: BTreeMap<String, [Vec<PathBuf>; 4]> = BTreeMap::new();
    for l in labels {
        if l.id.starts_with('m') || tune_speaker(&l.spk) != tuning {
            continue;
        }
        let Some(c) = label(&l.emo).filter(|c| *c < 4) else {
            continue;
        };
        let path = root.join("emo").join(format!("{}.wav", l.id));
        if path.is_file() {
            groups.entry(l.spk).or_default()[c].push(path);
        }
    }
    groups
        .into_values()
        .filter(|g| g.iter().all(|v| !v.is_empty()))
        .map(|g| {
            g.map(|mut paths| {
                paths.sort();
                paths.iter().flat_map(|p| wav(p)).collect()
            })
        })
        .collect()
}
fn repeat_audio(source: &[f32], seconds: usize) -> Vec<f32> {
    source
        .iter()
        .copied()
        .cycle()
        .take(seconds * 16000)
        .collect()
}

#[test]
#[ignore = "sad task tuning speakers only, cached clip and calm-reading checks"]
fn grid_experiment_sad() {
    let root = assets().unwrap();
    let path = model_path().unwrap();
    let sets = record_clips(&root, &path);
    let acted: Vec<_> = sets[0].iter().collect();
    for (name, params) in [("before", task_before()), ("after", Params::default())] {
        let scores = clip_scores(&acted, 4, &Tune::default(), &params, Some(true));
        eprintln!("SAD TUNE {name}: {scores:?}");
        for speaker in ARCTIC_TUNE {
            let audio = reading(&root, speaker, READING_SECONDS);
            let s = replay(&audio, Some(&path), params, &Tune::default(), NORMAL_COST);
            eprintln!(
                "SAD READING TUNE {name} {speaker}: changes_per_minute={:.3} sad_per_minute={:.3}",
                s.per_minute(),
                s.sad_entries as f64 / (s.seconds / 60.)
            );
        }
    }
}

#[test]
#[ignore = "paired report-speaker calm reading on the fixed 200 ms clock"]
fn calm_reference() {
    let root = assets().unwrap();
    let path = model_path().unwrap();
    for (name, params) in [("before", task_before()), ("after", Params::default())] {
        let mut rates = Vec::new();
        for speaker in ARCTIC_REPORT {
            let s = replay(
                &reading(&root, speaker, READING_SECONDS),
                Some(&path),
                params,
                &Tune::default(),
                NORMAL_COST,
            );
            eprintln!(
                "CALM {name} {speaker} cost_ms=200: changes_per_minute={:.3} sad_per_minute={:.3}",
                s.per_minute(),
                s.sad_entries as f64 / (s.seconds / 60.)
            );
            rates.push(s.per_minute());
        }
        if name == "after" {
            assert!(rates.iter().all(|r| *r <= MOOD_CHANGES_MAX_SPEAKER));
            assert!(rates.iter().sum::<f64>() / rates.len() as f64 <= MOOD_CHANGES_MAX_MEAN);
        }
    }
}

#[test]
#[ignore = "reference timeline for the temporary joined WAV consumer check"]
fn consumer_reference() {
    let root = assets().unwrap();
    let path = model_path().unwrap();
    let streams = acted_streams(&root, false);
    let sources = &streams[1];
    let mut audio = Vec::new();
    for emotional in 1..4 {
        audio.extend(repeat_audio(&sources[0], 40));
        audio.extend(repeat_audio(&sources[emotional], 8));
    }
    audio.extend(vec![0.; 12 * 16000]);
    let (e, fault) = Emotion::new(Some(&path));
    assert_eq!(fault, None);
    let mut e = e.simulated(NORMAL_COST);
    let mut last = Mood::Neutral;
    for b in blocks(&audio) {
        let o = e.process(&b, gate(&b)).unwrap();
        if o.mood != last {
            eprintln!(
                "JOINED reference seconds={:.3} mood={:?}",
                (b.start + 256) as f64 / 16000.,
                o.mood
            );
            last = o.mood;
        }
    }
}

#[derive(Default)]
struct Detection {
    total: usize,
    delays: Vec<f64>,
    already_active: usize,
}
impl Detection {
    fn report(&mut self) -> String {
        self.delays.sort_by(f64::total_cmp);
        let median = if self.delays.is_empty() {
            f64::NAN
        } else {
            let n = self.delays.len();
            (self.delays[(n - 1) / 2] + self.delays[n / 2]) / 2.
        };
        format!(
            "hits={} within_4s={} trials={} rate={:.3} median_seconds={median:.3} already_active={}",
            self.delays.len(),
            self.delays.iter().filter(|d| **d <= 4.).count(),
            self.total,
            self.delays.len() as f64 / self.total.max(1) as f64,
            self.already_active
        )
    }
}

#[test]
#[ignore = "neutral-to-emotion and sustained-excitement streaming response, simulated clock"]
fn streaming_response() {
    let (Some(root), Some(path)) = (assets(), model_path()) else {
        panic!("streaming response needs external assets and model");
    };
    let tuning = std::env::var_os("ATORIE_VOICE_TUNE_ONLY").is_some();
    let streams = acted_streams(&root, tuning);
    assert!(!streams.is_empty());
    for (name, params) in [("before", task_before()), ("after", Params::default())] {
        if std::env::var("ATORIE_VOICE_VARIANT").is_ok_and(|v| !name.contains(&v)) {
            continue;
        }
        for cost in [NORMAL_COST, SLOW_COST] {
            let mut results: [[Detection; 3]; 2] = Default::default();
            let (e, fault) = Emotion::new(Some(&path));
            assert_eq!(fault, None);
            let mut e = e.simulated(cost);
            for (speaker, sources) in streams.iter().enumerate() {
                for emotional in 1..4 {
                    for (sustained, target_seconds) in [(0, 8), (1, 68)] {
                        e = Emotion {
                            classifier: e.classifier.take(),
                            params,
                            priority: e.priority,
                            ..Emotion::default()
                        }
                        .simulated(cost);
                        let mut audio = repeat_audio(&sources[0], 40);
                        audio.extend(repeat_audio(&sources[emotional], target_seconds));
                        audio.extend(repeat_audio(&sources[0], 2));
                        let onset = 40 + target_seconds - 8;
                        let mut delay = None;
                        let mut prior = Mood::Neutral;
                        let mut already_active = false;
                        for b in blocks(&audio) {
                            let runs = e.runs;
                            let prior_smooth = e.rules.smooth;
                            let last_run = e.last_run;
                            if b.start == (onset * 16000) as u64 && class(prior) == emotional {
                                delay = Some(0.);
                                already_active = true;
                            }
                            let o = e.process(&b, gate(&b)).unwrap();
                            let seconds = (b.start + 256) as f64 / 16000.;
                            if tuning
                                && std::env::var_os("ATORIE_VOICE_DIAG").is_some()
                                && e.runs != runs
                                && seconds >= onset as f64
                                && seconds <= onset as f64 + 4.
                            {
                                let z = e.rules.smooth.unwrap_or([0.; 8]);
                                let p = e.rules.prob.unwrap_or([0.; 5]);
                                let dt = (b.start + 256
                                    - last_run.unwrap_or(b.start.saturating_sub(15744)))
                                    as f32
                                    / 16000.;
                                let alpha = 1. - (-dt / params.smooth_seconds).exp();
                                let raw = prior_smooth.map_or(z, |prev| {
                                    std::array::from_fn(|i| prev[i] + (z[i] - prev[i]) / alpha)
                                });
                                eprintln!(
                                    "DIAG speaker={} emotion={emotional} sustained={sustained} cost={} t={:.3} z={z:.3?} p={p:.3?} arousal={:.3} raw_s={:.3} raw_arousal={:.3} neutral={} mood={:?}",
                                    speaker + 1,
                                    cost.as_millis(),
                                    seconds - onset as f64,
                                    rules::scores(z, Mode::Model).0,
                                    raw[4],
                                    rules::scores(raw, Mode::Model).0,
                                    rules::neutral_evidence(&p, &params),
                                    o.mood
                                );
                            }
                            if b.start < (onset * 16000) as u64 {
                                prior = o.mood;
                                continue;
                            }
                            if seconds >= onset as f64
                                && class(o.mood) == emotional
                                && delay.is_none()
                            {
                                delay = Some(seconds - onset as f64);
                            }
                        }
                        let r = &mut results[sustained][emotional - 1];
                        r.total += 1;
                        if let Some(d) = delay {
                            r.delays.push(d);
                            r.already_active += usize::from(already_active);
                        }
                        if std::env::var_os("ATORIE_VOICE_DIAG").is_some() {
                            eprintln!(
                                "TRIAL {name} tune={tuning} speaker={} emotion={emotional} sustained={sustained} cost={} delay={delay:?}",
                                speaker + 1,
                                cost.as_millis()
                            );
                        }
                    }
                }
            }
            for (sustained, group) in results.iter_mut().enumerate() {
                for (emotion, result) in ["happy-or-hype", "angry", "sad"].into_iter().zip(group) {
                    eprintln!(
                        "STREAM {name} tune={tuning} cost_ms={} after_excited_seconds={} {emotion}: {}",
                        cost.as_millis(),
                        sustained * 60,
                        result.report()
                    );
                }
            }
        }
    }
}

/// Rules at the start of the sad task, independent of subsequent default tuning.
pub(super) fn task_before() -> Params {
    Params {
        floor: baseline::FLOORS,
        p_min: [0.02, 0.05, 0.015, 0., 0.02],
        basic_run: 3,
        smooth_seconds: 0.5,
        model_run: 1,
        warmup: 2,
        calm_baseline: true,
        calm_z: 1.5,
        learn_windows: 10,
        expressive_weight: 0.1,
        neutral_min: Some(0.1),
        absolute_min: Some([0.06, 0.08]),
        happy_rescue: false,
    }
}

/// One opening emotion and profile condition, over the speakers.
#[derive(Clone)]
struct Recovery {
    trials: usize,
    passed: usize,
    minimum_neutral: f64,
    maximum_delay: f64,
}
impl Default for Recovery {
    fn default() -> Self {
        Self {
            trials: 0,
            passed: 0,
            minimum_neutral: 1.,
            maximum_delay: 0.,
        }
    }
}

#[test]
#[ignore = "atypical opening and stale profile followed by steady neutral speech"]
fn atypical_start_recovers() {
    let root = assets().unwrap();
    let path = model_path().unwrap();
    let tuning = std::env::var_os("ATORIE_VOICE_TUNE_ONLY").is_some();
    let streams = acted_streams(&root, tuning);
    assert!(!streams.is_empty());
    let (mut e, fault) = Emotion::new(Some(&path));
    assert_eq!(fault, None);
    let mut failures = Vec::new();
    for (name, params) in [("before", task_before()), ("after", Params::default())] {
        if std::env::var("ATORIE_VOICE_VARIANT").is_ok_and(|v| !name.contains(&v)) {
            continue;
        }
        let mut results: [[Recovery; 3]; 2] = Default::default();
        for (speaker, sources) in streams.iter().enumerate() {
            for emotional in 1..4 {
                // The profile is numeric calibration-like evidence from this speaker's
                // atypical voice, not a label or a hand-picked neutral anchor.
                let expressive = repeat_audio(&sources[emotional], 5);
                let (x, _) = e.extract(&expressive[..48000]);
                let profile = ProfilePart {
                    mean: x.unwrap(),
                    sd: params.floor,
                };
                for saved in [false, true] {
                    e = Emotion {
                        classifier: e.classifier.take(),
                        params,
                        priority: e.priority,
                        ..Emotion::default()
                    }
                    .simulated(NORMAL_COST);
                    let mut audio = if saved {
                        e.load_profile(Some(&profile));
                        Vec::new()
                    } else {
                        expressive.clone()
                    };
                    let neutral_at = if saved { 0. } else { 5. };
                    audio.extend(repeat_audio(&sources[0], if saved { 180 } else { 175 }));
                    let mut neutral_start = None;
                    let mut recovered = None;
                    let mut neutral_tail = 0usize;
                    let mut tail = 0usize;
                    for b in blocks(&audio) {
                        let o = e.process(&b, gate(&b)).unwrap();
                        let t = (b.start + 256) as f64 / 16000.;
                        if b.start >= 120 * 16000 {
                            tail += 1;
                            neutral_tail += usize::from(o.mood == Mood::Neutral);
                        }
                        if t < neutral_at {
                            continue;
                        }
                        if o.mood == Mood::Neutral {
                            let start = *neutral_start.get_or_insert(t);
                            if recovered.is_none() && t - start >= 5. {
                                recovered = Some(t - neutral_at);
                            }
                        } else {
                            neutral_start = None;
                        }
                    }
                    let fraction = neutral_tail as f64 / tail as f64;
                    let passed = recovered.is_some_and(|s| s <= 30.) && fraction >= 0.90;
                    let r = &mut results[usize::from(saved)][emotional - 1];
                    r.trials += 1;
                    r.passed += usize::from(passed);
                    r.minimum_neutral = r.minimum_neutral.min(fraction);
                    let delay = recovered.unwrap_or(f64::INFINITY);
                    r.maximum_delay = r.maximum_delay.max(delay);
                    if name == "after" && !passed {
                        failures.push(format!("speaker ordinal {} emotion={emotional} saved={saved} neutral={fraction:.3} recovery={delay:.3}", speaker + 1));
                    }
                }
            }
        }
        for (saved, group) in results.iter().enumerate() {
            for (emotion, r) in ["happy", "angry", "sad"].into_iter().zip(group) {
                eprintln!(
                    "RECOVERY {name} tune={tuning} saved={saved} opening={emotion} passed={}/{} minimum_last_minute_neutral={:.3} maximum_recovery_seconds={:.3}",
                    r.passed, r.trials, r.minimum_neutral, r.maximum_delay
                );
            }
        }
    }
    assert!(failures.is_empty(), "neutral recovery: {failures:?}");
}
