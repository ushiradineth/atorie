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
            "hits={} trials={} rate={:.3} median_seconds={median:.3} already_active={}",
            self.delays.len(),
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
    let tuning = std::env::var_os("MOPE_VOICE_TUNE_ONLY").is_some();
    let streams = acted_streams(&root, tuning);
    assert!(!streams.is_empty());
    for (name, params) in [("before", previous_params()), ("after", Params::default())] {
        if std::env::var("MOPE_VOICE_VARIANT").is_ok_and(|v| !name.contains(&v)) {
            continue;
        }
        for cost in [NORMAL_COST, SLOW_COST] {
            let mut results: [[Detection; 3]; 2] = Default::default();
            let (e, fault) = Emotion::new(Some(&path));
            assert_eq!(fault, None);
            let mut e = e.simulated(cost);
            for sources in &streams {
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
                            if b.start == (onset * 16000) as u64 && class(prior) == emotional {
                                delay = Some(0.);
                                already_active = true;
                            }
                            let o = e.process(&b, gate(&b)).unwrap();
                            let seconds = (b.start + 256) as f64 / 16000.;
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
    let tuning = std::env::var_os("MOPE_VOICE_TUNE_ONLY").is_some();
    let streams = acted_streams(&root, tuning);
    assert!(!streams.is_empty());
    let (mut e, fault) = Emotion::new(Some(&path));
    assert_eq!(fault, None);
    let mut failures = Vec::new();
    for (name, params) in [("before", previous_params()), ("after", Params::default())] {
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
