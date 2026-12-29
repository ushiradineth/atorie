use super::rules::Params;
use super::*;
use crate::wire::Allowed;
#[test]
fn level_examples() {
    let mut z = [0.; 8];
    z[5] = 1.5;
    let l = |m, z, a, s, t, mode| rules::intensity(m, z, a, s, t, mode);
    assert!((l(Mood::Angry, z, 0., 1., 0., Mode::Model) - 0.75).abs() < 1e-6);
    assert!((l(Mood::Angry, z, 0., 1., 5., Mode::Model) - 0.454898).abs() < 1e-5);
    z[5] = 0.8;
    assert!((l(Mood::Angry, z, 0., 2., 0., Mode::Model) - 0.833333).abs() < 1e-5);
    z[3] = 1.3;
    assert!((l(Mood::Hype, z, 0.92, 1., 0., Mode::Model) - 0.65).abs() < 1e-5);
    z[3] = 0.4;
    assert_eq!(l(Mood::Happy, z, 0., 1., 0., Mode::Model), 0.);
    assert!((l(Mood::Hype, z, 1.1, 1., 0., Mode::Basic) - 0.6).abs() < 1e-5);
    assert_eq!(l(Mood::Angry, z, 0., 1., 10., Mode::Model), 0.);
}
#[test]
fn baseline_excludes_current_floors_and_roundtrip() {
    let mut b = Baseline::default();
    for _ in 0..5 {
        assert!(b.z([9.; 8], &super::baseline::FLOORS, 5).is_none());
        b.push([2.; 8], 1.);
    }
    assert_eq!(
        b.z([3.; 8], &super::baseline::FLOORS, 5).unwrap(),
        [1., 2., 2., 1., 1., 1., 2., 1.]
    );
    let profile = b.profile().unwrap();
    assert_eq!(
        Baseline::from_profile(&profile).z([3.; 8], &super::baseline::FLOORS, 5),
        b.z([3.; 8], &super::baseline::FLOORS, 5)
    );
    b.push([100.; 8], 1.);
    assert!(b.z([3.; 8], &super::baseline::FLOORS, 5).unwrap()[0] < 0.);
}
#[test]
fn reads_only_two_rows_and_softmaxes_all_columns() {
    let tags = model::tags_from_rows(|r| {
        assert!(r == 1 || r == 2, "text or language row accessed");
        let mut v = vec![-100.; 25055];
        if r == 1 {
            v[25001] = 0.;
            v[25009] = 0.;
        } else {
            v[24997] = 0.;
        }
        v
    })
    .unwrap();
    assert!((tags.log_emotion[0] - (0.5001_f32).ln()).abs() < 1e-5);
    assert_eq!(tags.laughter, 1.);
}
#[test]
fn formulas_unclamped() {
    assert_eq!(
        rules::scores([2., 3., 4., 6., -2., 4., 0., 1.], Mode::Basic),
        (3.2, 0.)
    );
    assert_eq!(
        rules::scores([2., 3., 4., 6., -2., 4., 0., 1.], Mode::Model),
        (3.1, 1.)
    );
}
fn decision(r: &mut Rules, z: [f32; 8], at: u64, t: &Tune) -> Output {
    r.update(z, [1.; 5], 1., &Params::default());
    r.tick(
        at,
        0.,
        Mode::Model,
        t,
        &Params::default(),
        true,
        None,
        16000,
    )
}
#[test]
fn clear_anger_and_sadness_enter_immediately_then_hold() {
    let t = Tune::default();
    let mut r = Rules::default();
    let mut z = [0.; 8];
    z[5] = 4.;
    z[..3].fill(2.);
    assert_eq!(decision(&mut r, z, 16000, &t).mood, Mood::Angry);
    assert_eq!(decision(&mut r, z, 32000, &t).mood, Mood::Angry);
    let mut happy = [0.; 8];
    happy[3] = 8.;
    assert_eq!(decision(&mut r, happy, 48000, &t).mood, Mood::Angry);
    assert_eq!(decision(&mut r, happy, 96000, &t).mood, Mood::Hype);
    let mut r = Rules::default();
    let mut sad = [-3.; 8];
    sad[4] = 4.;
    assert_eq!(decision(&mut r, sad, 16000, &t).mood, Mood::Sad);
    assert_eq!(decision(&mut r, sad, 32000, &t).mood, Mood::Sad);
    let mut r = Rules::default();
    let mut z = [0.; 8];
    z[3] = 1.1;
    assert_eq!(decision(&mut r, z, 16000, &t).mood, Mood::Happy);
    set_state(&mut r, [0., 0., 0., 0.6, 0., 0., 0., 0.]);
    assert_eq!(
        r.tick(
            96000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            false,
            None,
            16000
        )
        .mood,
        Mood::Happy
    );
    set_state(&mut r, [0.; 8]);
    assert_eq!(
        r.tick(
            112000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            false,
            None,
            16000
        )
        .mood,
        Mood::Neutral
    );
}
#[test]
fn switches_surprise_deadline_laugh_expiry_and_silence_override_hold() {
    let mut r = Rules::default();
    let mut t = Tune::default();
    decision(&mut r, [0.; 8], 0, &t);
    let mut z = [0.; 8];
    z[7] = 8.;
    assert_eq!(decision(&mut r, z, 16000, &t).mood, Mood::Surprised);
    assert_eq!(
        r.tick(
            40000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            false,
            Some(0.6),
            16000
        )
        .mood,
        Mood::Neutral
    );
    assert!(r.output.laugh);
    // Held through the next analysed window (one period) plus one second.
    assert!(
        r.tick(
            56000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            false,
            None,
            16000
        )
        .laugh
    );
    assert!(
        !r.tick(
            72000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            false,
            None,
            16000
        )
        .laugh
    );
    assert_eq!(r.output.mood, Mood::Neutral);
    set_state(&mut r, [3.; 8]);
    t.hold = 20.;
    r.tick(56000, 0., Mode::Basic, &t, &two(), true, None, 16000);
    r.tick(60000, 0., Mode::Basic, &t, &two(), true, None, 16000);
    assert_eq!(r.output.mood, Mood::Hype);
    assert_eq!(
        r.tick(
            220000,
            10.,
            Mode::Basic,
            &t,
            &Params::default(),
            false,
            None,
            16000
        )
        .mood,
        Mood::Neutral
    );
    t.allow.clear();
    r.tick(
        230000,
        0.,
        Mode::Model,
        &t,
        &Params::default(),
        false,
        Some(1.),
        16000,
    );
    assert_eq!(r.output.mood, Mood::Neutral);
    assert!(!r.output.laugh);
    t.allow = vec![Allowed::Hype];
    t.mood = 0;
    assert_eq!(
        r.tick(240000, 0., Mode::Basic, &t, &two(), true, None, 16000)
            .mood,
        Mood::Neutral
    );
}
#[test]
fn sensitivity_divides_thresholds_once() {
    let mut r = Rules::default();
    set_state(&mut r, [0., 0., 0., 0.8, 0., 0., 0., 0.]);
    let t = Tune {
        sense: 2.,
        ..Tune::default()
    };
    let o = r.tick(
        16000,
        0.,
        Mode::Model,
        &t,
        &Params::default(),
        true,
        None,
        16000,
    );
    assert_eq!(o.mood, Mood::Happy);
    assert!((o.level - 1.).abs() < 1e-6);
}
#[test]
fn budget_rest_is_four_times_work() {
    use std::time::Duration;
    assert_eq!(
        Budget::rest(Duration::from_millis(350)),
        Duration::from_millis(1400)
    );
}
#[test]
fn frontend_saved_kaldi_reference() {
    let r: serde_json::Value =
        serde_json::from_str(include_str!("../../tests/emotion/fbank-reference.json")).unwrap();
    let n = r["samples"].as_u64().unwrap() as usize;
    let x = synthetic(n);
    let f = features::Frontend::default().extract(&x, &[0.; 560], &[1.; 560]);
    let expected = r["features"].as_array().unwrap();
    assert_eq!(f.len(), expected.len());
    let max = f
        .iter()
        .zip(expected)
        .map(|(a, b)| (*a - b.as_f64().unwrap() as f32).abs())
        .fold(0., f32::max);
    assert!(max < 0.012, "fbank reference max error {max}");
}
pub(super) fn synthetic(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| {
            let v = (i as u32).wrapping_mul(1664525).wrapping_add(1013904223);
            ((v >> 16) as i32 - 32768) as f32 / 65536.
        })
        .collect()
}
#[test]
#[ignore = "external SenseVoice required; tools/voice-eval.sh --model FILE"]
fn optional_model_matches_saved_ort_and_rejects_other_graphs() {
    let Some(path) = std::env::var_os("ATORIE_SENSEVOICE_MODEL") else {
        eprintln!(
            "SKIP SenseVoice: set ATORIE_SENSEVOICE_MODEL to the external verified model (tools/voice-eval.sh)"
        );
        return;
    };
    let mut m = SenseVoice::load(Path::new(&path)).expect("supplied model must load");
    let tags = m.predict(&synthetic(48000)).unwrap();
    let reference: serde_json::Value =
        serde_json::from_str(include_str!("../../tests/emotion/model-reference.json")).unwrap();
    for (i, value) in tags.log_emotion.iter().enumerate() {
        assert!(
            (*value - reference["log_emotion"][i].as_f64().unwrap() as f32).abs() < 0.15,
            "model probability differs from saved ORT reference at emotion {i}"
        );
    }
    assert!((tags.laughter - reference["laughter"].as_f64().unwrap() as f32).abs() < 0.02);
    if let Some(other) = std::env::var_os("ATORIE_SILERO_MODEL") {
        let (e, fault) = Emotion::new(Some(Path::new(&other)));
        assert_eq!(e.mode(), Mode::Basic);
        assert_eq!(fault, Some(crate::wire::Fault::ModelBad));
    }
}
#[test]
fn profile_fit_is_numeric_and_does_not_replace_active_baseline() {
    let mut e = Emotion::default();
    let old = ProfilePart {
        mean: [2.; 8],
        sd: [3.; 8],
    };
    e.load_profile(Some(&old));
    let before = e.baseline.profile().unwrap();
    let talk: Vec<_> = (0..188)
        .map(|i| SpeechBlock {
            block: Block {
                start: i * 256,
                samples: std::array::from_fn(|j| {
                    let at = (i * 256 + j as u64) as f32;
                    (at * std::f32::consts::TAU * 200. / 16000.).sin() * 0.1
                }),
            },
            speech: true,
        })
        .collect();
    let fit = e.fit_baseline(&talk).unwrap();
    assert!(fit.valid());
    assert!((fit.mean[1] - 12.).abs() < 0.1);
    assert!(fit.mean[0] < -20. && fit.mean[0] > -30.);
    assert_eq!(e.baseline.profile(), Some(before));
}
#[test]
fn warmup_smoothing_missing_pitch_and_short_speech_budget_guard() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    struct Fake(Arc<AtomicUsize>);
    impl Classifier for Fake {
        fn predict(&mut self, _: &[f32]) -> Result<model::Tags, ()> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(model::Tags {
                log_emotion: [0.; 5],
                laughter: 1.,
            })
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let mut e = Emotion {
        classifier: Some(Box::new(Fake(calls.clone()))),
        priority: true,
        ..Emotion::default()
    };
    // A long window with <1.2 s confirmed speech must not run the classifier.
    for i in 0..188 {
        e.process(
            &Block {
                start: i * 256,
                samples: [0.; 256],
            },
            i < 50,
        );
    }
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    // An unvoiced laughing event may still set laugh, without inventing pitch features.
    for i in 188..376 {
        e.process(
            &Block {
                start: i * 256,
                samples: [0.; 256],
            },
            true,
        );
    }
    assert!(calls.load(Ordering::Relaxed) > 0);
    assert!(e.rules.output.laugh);
    assert!(e.baseline.profile().is_none());
    let mut r = Rules::default();
    r.update([2.; 8], [1.; 5], 1., &Params::default());
    assert_eq!(r.smooth, Some([2.; 8]));
    r.update([4.; 8], [1.; 5], 1., &Params::default());
    let alpha = 1. - (-1f32 / Params::default().smooth_seconds).exp();
    assert!((r.smooth.unwrap()[0] - (2. + 2. * alpha)).abs() < 1e-6);
}
#[test]
fn silence_does_not_reactivate_stale_mood_at_first_speech_block() {
    let mut r = Rules::default();
    let t = Tune::default();
    r.update([3.; 8], [1.; 5], 1., &Params::default());
    assert_eq!(
        r.tick(0, 0., Mode::Basic, &t, &two(), true, None, 16000)
            .mood,
        Mood::Neutral
    );
    assert_eq!(
        r.tick(16000, 0., Mode::Basic, &t, &two(), true, None, 16000)
            .mood,
        Mood::Hype
    );
    assert_eq!(
        r.tick(
            160000,
            10.,
            Mode::Basic,
            &t,
            &Params::default(),
            false,
            None,
            16000
        )
        .mood,
        Mood::Neutral
    );
    assert_eq!(
        r.tick(160256, 0., Mode::Basic, &t, &two(), false, None, 16000)
            .mood,
        Mood::Neutral
    );
}
#[test]
fn no_token_table_is_packaged() {
    // Packaging invariant: classification constants are sufficient; neither runtime
    // nor evaluation may need an adjacent vocabulary file to run.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for p in [
        "src/emotion/tokens.txt",
        "assets/tokens.txt",
        "tests/emotion/tokens.txt",
    ] {
        assert!(!root.join(p).exists());
    }
}
#[test]
fn intensity_recomputes_once_per_second_and_edges_bypass_cadence() {
    let mut r = Rules::default();
    let t = Tune {
        hold: 20.,
        ..Tune::default()
    };
    r.update([2.; 8], [1.; 5], 1., &Params::default());
    r.tick(0, 0., Mode::Basic, &t, &two(), true, None, 16000);
    let start = r.tick(16000, 3., Mode::Basic, &t, &two(), true, None, 16000);
    let held = r.tick(
        16256,
        3.016,
        Mode::Basic,
        &t,
        &Params::default(),
        false,
        None,
        16000,
    );
    assert_eq!(start.level, held.level);
    assert!(
        r.tick(32000, 4., Mode::Basic, &t, &two(), false, None, 16000)
            .level
            < start.level
    );
    let mut t = t;
    t.mood = 0;
    let disabled = r.tick(
        32256,
        4.016,
        Mode::Basic,
        &t,
        &Params::default(),
        false,
        None,
        16000,
    );
    assert_eq!(disabled.mood, Mood::Neutral);
    assert_eq!(disabled.level, 0.);
}
#[test]
fn rival_needs_point_four_margin_and_surprise_can_interrupt_hold() {
    let t = Tune::default();
    let mut r = Rules::default();
    set_state(&mut r, [0., 0., 0., 2., 0., 0., 0., 0.]);
    assert_eq!(
        r.tick(
            16000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Happy
    );
    set_state(&mut r, [0., 0., 0., 2., 0., 2.3, 0., 0.]);
    r.tick(
        96000,
        0.,
        Mode::Model,
        &t,
        &Params::default(),
        true,
        None,
        16000,
    );
    assert_eq!(
        r.tick(
            112000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Happy
    );
    set_state(&mut r, [0., 0., 0., 2., 0., 3., 0., 0.]);
    assert_eq!(
        r.tick(
            128000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Angry
    );
    set_state(&mut r, [2., 2., 2., 0., 0., 4., 0., 10.]);
    assert_eq!(
        r.tick(
            144000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Surprised
    );
}
#[test]
fn all_allow_switches_apply_without_restart_and_mood_off_keeps_laugh() {
    use crate::wire::Allowed::*;
    for (disabled, z, forbidden) in [
        (Happy, [0., 0., 0., 2., 0., 0., 0., 0.], Mood::Happy),
        (Hype, [3., 3., 3., 3., 0., 0., 0., 0.], Mood::Hype),
        (Angry, [2., 2., 2., 0., 0., 4., 0., 0.], Mood::Angry),
        (Sad, [-3., -3., -3., 0., 4., 0., 0., 0.], Mood::Sad),
        (Surprised, [0., 0., 0., 0., 0., 0., 0., 4.], Mood::Surprised),
    ] {
        let mut r = Rules::default();
        set_state(&mut r, z);
        let mut t = Tune::default();
        r.tick(
            16000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            true,
            None,
            16000,
        );
        r.tick(
            32000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            true,
            None,
            16000,
        );
        assert_eq!(r.output.mood, forbidden);
        t.allow.retain(|x| *x != disabled);
        r.retune();
        assert_ne!(
            r.tick(
                32256,
                0.,
                Mode::Model,
                &t,
                &Params::default(),
                false,
                None,
                16000
            )
            .mood,
            forbidden
        );
    }
    let mut r = Rules::default();
    set_state(&mut r, [3.; 8]);
    let t = Tune {
        mood: 0,
        ..Tune::default()
    };
    let o = r.tick(
        16000,
        0.,
        Mode::Model,
        &t,
        &Params::default(),
        true,
        Some(0.9),
        16000,
    );
    assert_eq!(o.mood, Mood::Neutral);
    assert!(o.laugh);
    assert!(
        !r.tick(
            16256,
            0.,
            Mode::Basic,
            &t,
            &Params::default(),
            false,
            Some(0.9),
            16000
        )
        .laugh
    );
}
#[test]
fn baseline_half_life_is_three_minutes_of_speech() {
    let mut b = Baseline::default();
    b.push([0.; 8], 0.);
    b.push([2.; 8], 180.);
    let p = b.profile().unwrap();
    assert!((p.mean[0] - 4. / 3.).abs() < 1e-6);
    assert!((p.sd[0] - (8_f32 / 9.).sqrt()).abs() < 1e-6);
}
#[test]
fn prosody_uses_semitones_and_rejects_low_level_pitch_frames() {
    for hz in [100., 200., 320.] {
        let x: Vec<_> = (0..4800)
            .map(|i| (i as f32 * std::f32::consts::TAU * hz / 16000.).sin() * 0.1)
            .collect();
        let p = features::prosody(&x).unwrap();
        let expected = 12_f32 * (hz / 100.).log2();
        assert!((p[1] - expected).abs() < 0.2);
        assert!((p[2] - expected).abs() < 0.2);
        assert!((p[0] + 23.01).abs() < 0.1);
    }
    let mut x: Vec<_> = (0..4800)
        .map(|i| (i as f32 * std::f32::consts::TAU * 200. / 16000.).sin() * 0.00001)
        .collect();
    x.extend((0..4800).map(|i| (i as f32 * std::f32::consts::TAU * 100. / 16000.).sin() * 0.1));
    let p = features::prosody(&x).unwrap();
    assert!(p[2] < 0.3, "inaudible pitch entered the upper percentile");
}
#[cfg(target_os = "macos")]
#[test]
fn darwin_priority_changes_only_the_worker_thread() {
    fn qos() -> u32 {
        let mut class = libc::qos_class_t::QOS_CLASS_UNSPECIFIED;
        // SAFETY: the current pthread handle and output pointer are valid.
        assert_eq!(
            unsafe {
                libc::pthread_get_qos_class_np(
                    libc::pthread_self(),
                    &mut class,
                    std::ptr::null_mut(),
                )
            },
            0
        );
        class as u32
    }
    let before = qos();
    std::thread::spawn(|| {
        assert!(budget::lower_priority());
        assert_eq!(qos(), libc::qos_class_t::QOS_CLASS_UTILITY as u32);
    })
    .join()
    .unwrap();
    assert_eq!(qos(), before);
}
#[test]
fn happy_can_become_hype_after_hold_using_hypes_first_threshold_margin() {
    let mut r = Rules::default();
    let t = Tune::default();
    set_state(&mut r, [0., 0., 0., 2., 0., 0., 0., 0.]);
    assert_eq!(
        r.tick(
            16000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Happy
    );
    set_state(&mut r, [4., 4., 4., 2., 0., 0., 0., 0.]);
    assert_eq!(
        r.tick(
            32000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Happy
    );
    assert_eq!(
        r.tick(
            80000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Hype
    );
}

/// A window whose probabilities pass the absolute floors, as a live stream provides.
/// Two consecutive windows, for tests of the other basic rules that predate the three-window default.
fn two() -> Params {
    Params {
        basic_run: 2,
        ..Params::default()
    }
}
fn set_state(r: &mut Rules, z: [f32; 8]) {
    r.smooth = Some(z);
    r.prob = Some([1.; 5]);
}
#[test]
fn absolute_floor_rejects_a_relative_spike_in_model_mode() {
    // A large z-score from an implausibly small probability is not a mood.
    let t = Tune::default();
    let mut r = Rules::default();
    r.update(
        [0., 0., 0., 2., 0., 0., 0., 0.],
        [0.01, 0., 0., 0., 0.],
        1.,
        &Params::default(),
    );
    assert_eq!(
        r.tick(
            16000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Neutral
    );
    let mut r = Rules::default();
    r.update(
        [0., 0., 0., 2., 0., 0., 0., 0.],
        [0.2, 0., 0., 0., 0.],
        1.,
        &Params::default(),
    );
    assert_eq!(
        r.tick(
            16000,
            0.,
            Mode::Model,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Happy
    );
}
#[test]
fn basic_hype_needs_three_windows_in_a_row() {
    let t = Tune::default();
    let mut r = Rules::default();
    set_state(&mut r, [3.; 8]);
    assert_eq!(
        r.tick(
            0,
            0.,
            Mode::Basic,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Neutral
    );
    // A quiet window in between restarts the count; three in a row are needed.
    set_state(&mut r, [0.; 8]);
    assert_eq!(
        r.tick(
            16000,
            0.,
            Mode::Basic,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Neutral
    );
    set_state(&mut r, [3.; 8]);
    assert_eq!(
        r.tick(
            32000,
            0.,
            Mode::Basic,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Neutral
    );
    assert_eq!(
        r.tick(
            48000,
            0.,
            Mode::Basic,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Neutral
    );
    assert_eq!(
        r.tick(
            64000,
            0.,
            Mode::Basic,
            &t,
            &Params::default(),
            true,
            None,
            16000
        )
        .mood,
        Mood::Hype
    );
}

/// Counts classifier calls and answers instantly, for cadence tests.
struct Counting(std::sync::Arc<std::sync::atomic::AtomicUsize>);
impl model::Classifier for Counting {
    fn predict(&mut self, _: &[f32]) -> Result<model::Tags, ()> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(model::Tags {
            log_emotion: [-2.; 5],
            laughter: 0.,
        })
    }
}
/// A classifier that takes 250 ms per answer, slower than the 200 ms plan.
struct Slow;
impl model::Classifier for Slow {
    fn predict(&mut self, _: &[f32]) -> Result<model::Tags, ()> {
        std::thread::sleep(std::time::Duration::from_millis(250));
        Ok(model::Tags {
            log_emotion: [-2.; 5],
            laughter: 0.,
        })
    }
}
fn speech_tone(start: u64) -> Block {
    Block {
        start,
        samples: std::array::from_fn(|i| {
            ((start + i as u64) as f32 * 200. * std::f32::consts::TAU / 16000.).sin() * 0.1
        }),
    }
}
#[test]
fn cadence_follows_run_cost_on_the_audio_clock() {
    use std::sync::{Arc, atomic::AtomicUsize};
    fn runs(cost_ms: u64) -> usize {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut e = Emotion::default().simulated(std::time::Duration::from_millis(cost_ms));
        e.classifier = Some(Box::new(Counting(calls.clone())));
        for start in (0..10 * 16000u64).step_by(256) {
            e.process(&speech_tone(start), true);
        }
        calls.load(std::sync::atomic::Ordering::Relaxed)
    }
    // 200 ms: max(1 s, 5 x 0.2 s) = 1 s spacing. The first check falls 16 ms after the first
    // block, so runs fall at 2.016, 3.016 ... 9.016 s of audio.
    assert_eq!(runs(200), 8);
    // 500 ms: 2.5 s spacing.
    assert_eq!(runs(500), 4);
}
#[test]
fn live_pace_with_a_slow_model_drops_nothing_and_keeps_the_budget() {
    use std::{
        sync::mpsc::{TrySendError, sync_channel},
        thread,
        time::{Duration, Instant},
    };
    let seconds = 6u64;
    let blocks = seconds * 16000 / 256;
    let (tx, rx) = sync_channel::<Block>(256);
    let t0 = Instant::now();
    let producer = thread::spawn(move || {
        let mut dropped = 0u64;
        for i in 0..blocks {
            let due = t0 + Duration::from_micros(i * 16_000);
            thread::sleep(due.saturating_duration_since(Instant::now()));
            match tx.try_send(speech_tone(i * 256)) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => dropped += 1,
                Err(TrySendError::Disconnected(_)) => break,
            }
        }
        dropped
    });
    let mut e = Emotion {
        classifier: Some(Box::new(Slow)),
        cost: Cost::Measured,
        ..Emotion::default()
    };
    let mut expected = 0u64;
    let mut gaps = 0u64;
    let mut worst_lag = Duration::ZERO;
    while let Ok(block) = rx.recv() {
        if block.start != expected {
            gaps += 1;
        }
        expected = block.start + 256;
        let due = t0 + Duration::from_micros(block.start / 256 * 16_000);
        worst_lag = worst_lag.max(Instant::now().saturating_duration_since(due));
        e.process(&block, true);
    }
    let dropped = producer.join().unwrap();
    let elapsed = t0.elapsed().as_secs_f64();
    let share = e.run_time.as_secs_f64() / elapsed;
    eprintln!(
        "paced: runs={} max_run_ms={} share={share:.3} worst_lag_ms={} dropped={dropped} gaps={gaps}",
        e.runs,
        e.max_run.as_millis(),
        worst_lag.as_millis()
    );
    assert_eq!(dropped, 0, "blocks were dropped");
    assert_eq!(gaps, 0, "the stream had gaps");
    assert!(
        worst_lag < Duration::from_secs(1),
        "analysis lagged the audio"
    );
    // Steady state is at most 20%. A short window can contain one whole run more than that
    // (the first run starts at 2 s), so one run is allowed at the edge.
    assert!(
        e.run_time.as_secs_f64() <= 0.20 * elapsed + e.max_run.as_secs_f64(),
        "analysis used more than 20% of one core"
    );
    assert!(share <= 1., "share is a fraction");
    assert!(e.runs >= 2, "analysis did not keep up its schedule");
}

#[test]
fn expressive_minute_does_not_replace_a_calm_baseline() {
    let params = Params::default();
    let calm = [-30., 10., 12., -5., -5., -5., -1., -5.];
    let excited = [-20., 18., 20., -1., -5., -5., -3., -5.];
    let mut b = Baseline::default();
    for _ in 0..40 {
        b.observe(calm, 1., &params);
    }
    let before = b.profile().unwrap();
    for _ in 0..60 {
        b.observe(excited, 1., &params);
    }
    assert!(b.profile().unwrap().mean[3] > before.mean[3]);
    let z = b.z(excited, &params.floor, params.warmup).unwrap();
    let pr = std::array::from_fn(|i| excited[3 + i].exp());
    let ready = rules::Ready {
        angry: true,
        sad: true,
        surprise: true,
        basic: true,
    };
    assert!(matches!(
        rules::choose(z, &pr, Mode::Model, &Tune::default(), ready, &params),
        Mood::Happy | Mood::Hype
    ));
    // Returning to ordinary speech still teaches a changed microphone level.
    let mut quiet = calm;
    quiet[0] -= 2.;
    let before_quiet = b.profile().unwrap().mean[0];
    b.observe(quiet, 1., &params);
    assert!(b.profile().unwrap().mean[0] < before_quiet);
}

#[test]
fn two_windows_bootstrap_and_saved_profiles_still_work() {
    let params = Params::default();
    let mut b = Baseline::default();
    assert!(b.z([1.; 8], &params.floor, params.warmup).is_none());
    b.push([0.; 8], 1.);
    assert!(b.z([1.; 8], &params.floor, params.warmup).is_none());
    b.push([0.; 8], 1.);
    assert!(b.z([1.; 8], &params.floor, params.warmup).is_some());
    let old_profile = r#"{"mean":[0,0,0,0,0,0,0,0],"sd":[1,1,1,1,1,1,1,1]}"#;
    let profile: ProfilePart = serde_json::from_str(old_profile).unwrap();
    let mut e = Emotion::default();
    e.load_profile(Some(&profile));
    assert_eq!(e.baseline.profile(), Some(profile));
    assert!(
        e.baseline
            .z([1.; 8], &params.floor, params.warmup)
            .is_some()
    );
}

#[test]
fn atypical_opening_recovers_on_steady_normal_speech() {
    let params = Params::default();
    let normal = [-25., 14., 16., -3., -5., -3., -1., -6.];
    let mut b = Baseline::default();
    for _ in 0..5 {
        b.observe([-40., 2., 4., -8., -1., -8., -4., -8.], 1., &params);
    }
    for _ in 0..30 {
        b.observe(normal, 1., &params);
    }
    assert!(
        b.z(normal, &params.floor, params.warmup)
            .unwrap()
            .iter()
            .all(|z| z.abs() < 0.6)
    );
    for _ in 0..145 {
        b.observe(normal, 1., &params);
    }
    assert!(
        b.z(normal, &params.floor, params.warmup)
            .unwrap()
            .iter()
            .all(|z| z.abs() < 0.2)
    );
}

#[test]
fn stale_saved_profile_recovers_on_steady_normal_speech() {
    let params = Params::default();
    for offset in [-1000., 1000.] {
        let mut b = Baseline::from_profile(&ProfilePart {
            mean: [offset; 8],
            sd: [0.01; 8],
        });
        for _ in 0..30 {
            b.observe([0.; 8], 1., &params);
        }
        assert!(
            b.z([0.; 8], &params.floor, params.warmup)
                .unwrap()
                .iter()
                .all(|z| z.abs() < 0.6)
        );
        for _ in 0..145 {
            b.observe([0.; 8], 1., &params);
        }
        assert!(
            b.z([0.; 8], &params.floor, params.warmup)
                .unwrap()
                .iter()
                .all(|z| z.abs() < 0.2)
        );
    }
}

#[test]
fn warm_baseline_eventually_learns_even_continuously_expressive_windows() {
    let params = Params::default();
    let calm = [-30., 10., 12., -5., -5., -5., -1., -5.];
    let changed = [-20., 18., 20., -1., -5., -5., -3., -5.];
    let mut b = Baseline::default();
    for _ in 0..200 {
        b.observe(calm, 1., &params);
    }
    for _ in 0..1800 {
        b.observe(changed, 1., &params);
    }
    assert!(
        b.z(changed, &params.floor, params.warmup)
            .unwrap()
            .iter()
            .all(|z| z.abs() < 0.2)
    );
}

#[test]
fn strong_neutral_evidence_interrupts_a_model_hold_but_not_basic_hype() {
    let params = Params::default();
    let t = Tune {
        hold: 20.,
        ..Tune::default()
    };
    let z = [2., 2., 2., 0., 0., 4., 0., 0.];
    let mut r = Rules::default();
    r.update(z, [0.01, 0.01, 0.4, 0.02, 0.01], 1., &params);
    assert_eq!(
        r.tick(16000, 0., Mode::Model, &t, &params, true, None, 16000)
            .mood,
        Mood::Angry
    );
    r.update(z, [0.01, 0.01, 0.01, 0.8, 0.01], 1., &params);
    assert_eq!(
        r.tick(32000, 0., Mode::Model, &t, &params, true, None, 16000)
            .mood,
        Mood::Neutral
    );
    let mut basic = Rules::default();
    let params = Params {
        basic_run: 1,
        ..params.for_mode(Mode::Basic)
    };
    basic.update(z, [0.01, 0.01, 0.01, 0.8, 0.01], 1., &params);
    assert_eq!(
        basic
            .tick(16000, 0., Mode::Basic, &t, &params, true, None, 16000)
            .mood,
        Mood::Hype
    );
}

#[test]
fn strong_absolute_model_evidence_has_visible_intensity_with_a_flat_baseline_score() {
    let params = Params::default();
    let t = Tune::default();
    for (mood, pr, prosody) in [
        (Mood::Happy, [0.072, 0.01, 0.01, 0.01, 0.01], 0.),
        (Mood::Angry, [0.01, 0.01, 0.096, 0.01, 0.01], 2.),
    ] {
        let mut r = Rules::default();
        let mut z = [0.; 8];
        z[..3].fill(prosody);
        r.update(z, pr, 1., &params);
        let out = r.tick(16000, 0., Mode::Model, &t, &params, true, None, 16000);
        assert_eq!(out.mood, mood);
        // p / floor - .5, with a flat z-score.
        assert!((out.level - 0.7).abs() < 0.001, "{}", out.level);
    }
}

#[test]
fn dominant_sad_alone_cannot_replace_relative_and_arousal_evidence() {
    let params = Params::default();
    let t = Tune::default();
    let ready = rules::Ready {
        angry: true,
        sad: true,
        surprise: true,
        basic: true,
    };
    // Prosody -.1, model arousal -.8: combined arousal -.45.
    let mut z = [-0.1, -0.1, -0.1, 0., 1.6, 0., 0., 0.];
    let sad = [0.001, 0.2, 0.001, 0.01, 0.001];
    let choose = |z, p| rules::choose(z, &p, Mode::Model, &t, ready, &params);
    assert_eq!(choose(z, sad), Mood::Neutral);
    z[..3].fill(-1.);
    assert_eq!(choose(z, sad), Mood::Sad);
    z[4] = 0.;
    assert_eq!(choose(z, sad), Mood::Neutral);
    z[4] = 1.6;
    let mut below_floor = sad;
    below_floor[1] = 0.04;
    assert_eq!(choose(z, below_floor), Mood::Neutral);
    let mut neutral = sad;
    neutral[3] = 0.3;
    assert_eq!(choose(z, neutral), Mood::Neutral);
    z[..3].fill(1.);
    assert_eq!(choose(z, sad), Mood::Neutral);
}

#[test]
fn rising_happy_evidence_names_hype_during_neutral_evidence_and_a_rival_hold() {
    let params = Params::default();
    let t = Tune {
        hold: 20.,
        ..Tune::default()
    };
    let mut r = Rules::default();
    r.update(
        [2., 2., 2., 0., 0., 4., 0., 0.],
        [0.001, 0.001, 0.4, 0.01, 0.001],
        1.,
        &params,
    );
    assert_eq!(
        r.tick(16000, 0., Mode::Model, &t, &params, true, None, 16000)
            .mood,
        Mood::Angry
    );
    let z = [3., 3., 3., 3., 0., 0., 0., 0.];
    let p = [0.04, 0.001, 0.001, 0.3, 0.001];
    assert!(rules::neutral_evidence(&p, &params));
    r.update(z, p, 2., &params);
    assert_eq!(
        r.tick(48000, 0., Mode::Model, &t, &params, true, None, 16000)
            .mood,
        Mood::Hype
    );
    // The same happy answer at an ordinary pitch/level must not override neutral.
    let mut quiet = Rules::default();
    quiet.update([0., 0., 0., 3., 0., 0., 0., 0.], p, 1., &params);
    assert_eq!(
        quiet
            .tick(16000, 0., Mode::Model, &t, &params, true, None, 16000)
            .mood,
        Mood::Neutral
    );
    let disabled = Tune {
        allow: vec![Allowed::Sad],
        ..t
    };
    let mut r = Rules::default();
    r.update(z, p, 1., &params);
    assert_eq!(
        r.tick(
            16000,
            0.,
            Mode::Model,
            &disabled,
            &params,
            true,
            None,
            16000
        )
        .mood,
        Mood::Neutral
    );
}
