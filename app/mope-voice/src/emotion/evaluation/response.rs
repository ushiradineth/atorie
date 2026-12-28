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
