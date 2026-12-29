use atorie_voice::{
    audio::{self, Block},
    calib::{Calibrator, Recording},
    emotion,
    engine::Engine,
    mouth,
    wire::*,
};
use std::{
    io::{self, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

fn block(start: u64, speech: bool) -> Block {
    Block {
        start,
        samples: [if speech { 0.1 } else { 0. }; 256],
    }
}
fn profile() -> Profile {
    Profile {
        version: 1,
        mouth: mouth::ProfilePart::default(),
        emotion: emotion::ProfilePart::default(),
    }
}
fn step(c: &mut Calibrator, duration: u64, speech: bool) -> (Option<Message>, Option<Recording>) {
    let mut result = (None, None);
    for i in 0..duration.div_ceil(256) {
        result = c.push(&block(i * 256, speech), speech);
    }
    result
}
fn recording(c: &mut Calibrator) -> Recording {
    for (i, duration) in [48000, 160000, 32000, 32000, 32000, 32000, 32000]
        .into_iter()
        .enumerate()
    {
        let (_, r) = step(c, duration, i > 0);
        if let Some(r) = r {
            return r;
        }
    }
    panic!("missing recording")
}
#[test]
fn calibration_steps_retry_cancel_failure_and_roundtrip() {
    let mut c = Calibrator::default();
    assert!(c.load(profile()));
    let old = c.profile().cloned().unwrap();
    assert!(matches!(
        c.start(),
        Message::Calib {
            step: Step::Quiet,
            ..
        }
    ));
    let (m, _) = step(&mut c, 48000, false);
    assert!(matches!(
        m,
        Some(Message::Calib {
            step: Step::Talk,
            ..
        })
    ));
    let (m, _) = step(&mut c, 160000, false);
    assert!(matches!(
        m,
        Some(Message::Calib {
            step: Step::Talk,
            ok: false,
            left: 10.
        })
    ));
    c.cancel();
    assert_eq!(c.profile(), Some(&old));
    assert!(c.status().is_none());
    c.start();
    let r = recording(&mut c);
    assert!(!r.quiet.is_empty() && !r.talk.is_empty());
    assert!(r.vowels.iter().all(|x| !x.is_empty()));
    let generation = c.generation();
    c.cancel();
    assert!(c.finish(generation, Some(profile())).is_none());
    assert_eq!(c.profile(), Some(&old));
    c.start();
    recording(&mut c);
    let result = c.finish(c.generation(), None).unwrap();
    assert!(matches!(
        result.0,
        Message::Calib {
            step: Step::Failed,
            ..
        }
    ));
    assert_eq!(c.profile(), Some(&old));
    c.start();
    for _ in 0..2 {
        step(&mut c, 48000, true);
    }
    let (m, _) = step(&mut c, 48000, true);
    assert!(matches!(
        m,
        Some(Message::Calib {
            step: Step::Failed,
            ..
        })
    ));
    assert_eq!(c.profile(), Some(&old));
    c.start();
    recording(&mut c);
    let mut bad = profile();
    bad.version = 42;
    assert!(c.finish(c.generation(), Some(bad)).unwrap().1.is_none());
    assert_eq!(c.profile(), Some(&old));
    c.start();
    recording(&mut c);
    let (m, p) = c.finish(c.generation(), Some(old.clone())).unwrap();
    assert!(matches!(
        m,
        Message::Calib {
            step: Step::Done,
            ..
        }
    ));
    let line = serde_json::to_string(&Command::Profile {
        data: Box::new(p.unwrap()),
    })
    .unwrap();
    assert!(line.len() < 4096);
    let Command::Profile { data } = Command::parse(&line).unwrap() else {
        panic!()
    };
    assert_eq!(*data, old);
    let mut restored = Calibrator::default();
    assert!(restored.load(*data));
    assert_eq!(c.profile(), restored.profile());
}

#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);
impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Sink {
    fn messages(&self) -> Vec<Message> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .map(|x| Message::parse(x).unwrap())
            .collect()
    }
}
struct FakeMouth {
    tunes: Arc<AtomicUsize>,
    loads: Arc<AtomicUsize>,
    bad_fit: bool,
}
impl mouth::Processor for FakeMouth {
    fn process(&mut self, b: &Block) -> mouth::Output {
        let speech = b.samples[0] > 0.;
        mouth::Output {
            open: if speech { 0.5 } else { 0. },
            v: [1., 0., 0., 0., 0.],
            db: if speech { -30. } else { -80. },
            noise: -70.,
            speech,
            confirmed: speech,
        }
    }
    fn tune(&mut self, _: &Tune) {
        self.tunes.fetch_add(1, Ordering::SeqCst);
    }
    fn load_profile(&mut self, _: Option<&mouth::ProfilePart>) {
        self.loads.fetch_add(1, Ordering::SeqCst);
    }
    fn fit_range(&self, _: &[Block], _: &[Block]) -> Option<mouth::ProfilePart> {
        (!self.bad_fit).then(mouth::ProfilePart::default)
    }
    fn fit_vowel(&self, shape: usize, _: &[Block]) -> Option<mouth::Template> {
        Some([shape as f32; 12])
    }
}
#[derive(Default)]
struct FakeEmotion {
    tunes: Arc<AtomicUsize>,
    loads: Arc<AtomicUsize>,
    entered: Option<mpsc::Sender<()>>,
    release: Option<mpsc::Receiver<()>>,
}
impl emotion::Processor for FakeEmotion {
    fn mode(&self) -> Mode {
        Mode::Basic
    }
    fn process(&mut self, _: &Block, _: bool) -> Option<emotion::Output> {
        if let Some(tx) = self.entered.take() {
            tx.send(()).unwrap();
            self.release.take().unwrap().recv().unwrap();
        }
        None
    }
    fn tune(&mut self, _: &Tune) {
        self.tunes.fetch_add(1, Ordering::SeqCst);
    }
    fn load_profile(&mut self, _: Option<&emotion::ProfilePart>) {
        self.loads.fetch_add(1, Ordering::SeqCst);
    }
    fn fit_baseline(&mut self, talk: &[emotion::SpeechBlock]) -> Option<emotion::ProfilePart> {
        assert!(!talk.is_empty());
        Some(emotion::ProfilePart::default())
    }
}
fn wait_for(mut condition: impl FnMut() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(1), "worker timeout");
        thread::sleep(Duration::from_millis(1));
    }
}
fn mouth() -> FakeMouth {
    FakeMouth {
        tunes: Arc::default(),
        loads: Arc::default(),
        bad_fit: false,
    }
}
#[test]
fn tune_and_profile_reach_both_modules_without_restart() {
    let m = mouth();
    let mt = m.tunes.clone();
    let ml = m.loads.clone();
    let e = FakeEmotion::default();
    let et = e.tunes.clone();
    let el = e.loads.clone();
    let mut engine = Engine::new(m, Sink::default(), move || (e, None), false);
    engine
        .command(Command::Tune {
            values: Tune {
                gate: -40.,
                ..Tune::default()
            },
        })
        .unwrap();
    engine
        .command(Command::Profile {
            data: Box::new(profile()),
        })
        .unwrap();
    wait_for(|| et.load(Ordering::SeqCst) == 2 && el.load(Ordering::SeqCst) == 1);
    assert_eq!(mt.load(Ordering::SeqCst), 2);
    assert_eq!(ml.load(Ordering::SeqCst), 1);
}
#[test]
fn slow_emotion_cannot_delay_mouth() {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let e = FakeEmotion {
        entered: Some(entered_tx),
        release: Some(release_rx),
        ..FakeEmotion::default()
    };
    let sink = Sink::default();
    let mut engine = Engine::new(mouth(), sink.clone(), move || (e, None), false);
    engine.event(audio::Event::Opened).unwrap();
    engine.event(audio::Event::Block(block(0, true))).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    // Worker is blocked until after these mouth messages have been observed.
    for i in 1..40 {
        engine
            .event(audio::Event::Block(block(i * 256, i % 2 == 0)))
            .unwrap();
    }
    let messages = sink.messages();
    assert_eq!(
        messages
            .iter()
            .filter(|m| matches!(m, Message::Mouth { .. }))
            .count(),
        40
    );
    release_tx.send(()).unwrap();
}
#[test]
fn full_engine_calibration_emits_seven_steps_done_and_one_profile() {
    let sink = Sink::default();
    let mut engine = Engine::new(
        mouth(),
        sink.clone(),
        || (FakeEmotion::default(), None),
        false,
    );
    engine
        .command(Command::Calibrate {
            op: Operation::Start,
        })
        .unwrap();
    let mut at = 0;
    for (i, duration) in [48000u64, 160000, 32000, 32000, 32000, 32000, 32000]
        .into_iter()
        .enumerate()
    {
        for _ in 0..duration.div_ceil(256) {
            engine.event(audio::Event::Block(block(at, i > 0))).unwrap();
            at += 256;
        }
    }
    wait_for(|| {
        engine.poll().unwrap();
        sink.messages()
            .iter()
            .any(|m| matches!(m, Message::Profile { .. }))
    });
    let messages = sink.messages();
    let mut steps: Vec<_> = messages
        .iter()
        .filter_map(|m| {
            if let Message::Calib { step, .. } = m {
                Some(*step)
            } else {
                None
            }
        })
        .collect();
    steps.dedup();
    assert_eq!(
        steps,
        vec![
            Step::Quiet,
            Step::Talk,
            Step::Aa,
            Step::Ih,
            Step::Ou,
            Step::Ee,
            Step::Oh,
            Step::Done
        ]
    );
    let profiles: Vec<_> = messages
        .iter()
        .filter(|m| matches!(m, Message::Profile { .. }))
        .collect();
    assert_eq!(profiles.len(), 1);
    let text = serde_json::to_string(profiles[0]).unwrap();
    assert!(text.len() < 4096);
    let Message::Profile { data } = profiles[0] else {
        panic!()
    };
    assert_eq!(data.mouth.vowels[4], [4.; 12]);
}
#[test]
fn failed_module_fit_does_not_load_new_profile() {
    let mut m = mouth();
    m.bad_fit = true;
    let loads = m.loads.clone();
    let sink = Sink::default();
    let mut engine = Engine::new(m, sink.clone(), || (FakeEmotion::default(), None), false);
    engine
        .command(Command::Profile {
            data: Box::new(profile()),
        })
        .unwrap();
    engine
        .command(Command::Calibrate {
            op: Operation::Start,
        })
        .unwrap();
    let mut at = 0;
    for (i, duration) in [48000u64, 160000, 32000, 32000, 32000, 32000, 32000]
        .into_iter()
        .enumerate()
    {
        for _ in 0..duration.div_ceil(256) {
            engine.event(audio::Event::Block(block(at, i > 0))).unwrap();
            at += 256;
        }
    }
    wait_for(|| {
        engine.poll().unwrap();
        sink.messages().iter().any(|m| {
            matches!(
                m,
                Message::Calib {
                    step: Step::Failed,
                    ..
                }
            )
        })
    });
    assert_eq!(loads.load(Ordering::SeqCst), 1);
    assert!(
        !sink
            .messages()
            .iter()
            .any(|m| matches!(m, Message::Profile { .. }))
    );
}

struct TimedEmotion {
    count: Arc<AtomicUsize>,
    entered: Option<mpsc::Sender<()>>,
    release: Option<mpsc::Receiver<()>>,
}
impl emotion::Processor for TimedEmotion {
    fn mode(&self) -> Mode {
        Mode::Basic
    }
    fn process(&mut self, b: &Block, _: bool) -> Option<emotion::Output> {
        if let Some(tx) = self.entered.take() {
            tx.send(()).unwrap();
            self.release.take().unwrap().recv().unwrap();
        }
        self.count.fetch_add(1, Ordering::SeqCst);
        Some(emotion::Output {
            mood: if b.start < 128000 {
                Mood::Hype
            } else {
                Mood::Neutral
            },
            level: if b.start < 128000 { 0.5 } else { 0. },
            ..emotion::Output::default()
        })
    }
    fn tune(&mut self, _: &Tune) {}
    fn load_profile(&mut self, _: Option<&emotion::ProfilePart>) {}
    fn fit_baseline(&mut self, _: &[emotion::SpeechBlock]) -> Option<emotion::ProfilePart> {
        Some(emotion::ProfilePart::default())
    }
}
#[test]
fn fast_replay_keeps_every_block_and_sample_timed_outputs_are_deterministic() {
    fn run(block_worker: bool) -> Vec<Message> {
        let count = Arc::new(AtomicUsize::new(0));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let e = TimedEmotion {
            count: count.clone(),
            entered: block_worker.then_some(entered_tx),
            release: block_worker.then_some(release_rx),
        };
        let sink = Sink::default();
        let mut engine = Engine::new(mouth(), sink.clone(), move || (e, None), true);
        engine.event(audio::Event::Opened).unwrap();
        wait_for(|| {
            engine.poll().unwrap();
            engine.initialized()
        });
        for i in 0..640 {
            engine
                .event(audio::Event::Block(block(i * 256, true)))
                .unwrap();
            if i == 0 && block_worker {
                entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
            }
            if !block_worker {
                thread::yield_now();
            }
        }
        if block_worker {
            release_tx.send(()).unwrap();
        }
        engine.event(audio::Event::End).unwrap();
        wait_for(|| {
            engine.poll().unwrap();
            count.load(Ordering::SeqCst) == 640
                && sink
                    .messages()
                    .iter()
                    .any(|m| matches!(m, Message::Mouth { open: 0., .. }))
        });
        let all = sink.messages();
        assert_eq!(count.load(Ordering::SeqCst), 640);
        all
    }
    assert_eq!(run(false), run(true));
}
#[test]
fn each_reopen_emits_ready_even_when_mode_does_not_change() {
    let sink = Sink::default();
    let mut engine = Engine::new(
        mouth(),
        sink.clone(),
        || (FakeEmotion::default(), None),
        false,
    );
    engine.event(audio::Event::Opened).unwrap();
    engine.event(audio::Event::Opened).unwrap();
    wait_for(|| {
        engine.poll().unwrap();
        sink.messages()
            .iter()
            .filter(|m| matches!(m, Message::Ready { .. }))
            .count()
            == 2
    });
}

struct ModelEmotion {
    arousal: f32,
    valence: f32,
    blocked_at: Option<u64>,
    entered: mpsc::Sender<u64>,
    release: mpsc::Receiver<()>,
}
impl emotion::Processor for ModelEmotion {
    fn mode(&self) -> Mode {
        Mode::Model
    }
    fn process(&mut self, block: &Block, speech: bool) -> Option<emotion::Output> {
        self.entered.send(block.start).unwrap();
        if self.blocked_at == Some(block.start) {
            self.release.recv().unwrap();
        }
        speech.then_some(emotion::Output {
            mood: Mood::Hype,
            level: 1.,
            arousal: self.arousal,
            valence: self.valence,
            laugh: true,
        })
    }
    fn tune(&mut self, _: &Tune) {}
    fn load_profile(&mut self, _: Option<&emotion::ProfilePart>) {}
    fn fit_baseline(&mut self, _: &[emotion::SpeechBlock]) -> Option<emotion::ProfilePart> {
        None
    }
}
fn model_emotion(blocked_at: Option<u64>) -> (ModelEmotion, mpsc::Receiver<u64>, mpsc::Sender<()>) {
    let (entered, observed) = mpsc::channel();
    let (release, waiting) = mpsc::channel();
    (
        ModelEmotion {
            arousal: 0.8,
            valence: 0.5,
            blocked_at,
            entered,
            release: waiting,
        },
        observed,
        release,
    )
}
fn assert_quiet(messages: &[Message]) {
    assert!(matches!(
        messages
            .iter()
            .rev()
            .find(|m| matches!(m, Message::Mouth { .. })),
        Some(Message::Mouth { open: 0., .. })
    ));
    assert!(matches!(
        messages
            .iter()
            .rev()
            .find(|m| matches!(m, Message::Mood { .. })),
        Some(Message::Mood {
            mood: Mood::Neutral,
            level: 0.,
            arousal: 0.,
            valence: 0.
        })
    ));
    assert!(matches!(
        messages
            .iter()
            .rev()
            .find(|m| matches!(m, Message::Laugh { .. })),
        Some(Message::Laugh { on: false })
    ));
}
#[test]
fn source_loss_closes_voice_but_silent_and_model_bad_do_not() {
    for code in [Fault::Lost, Fault::Busy, Fault::Denied, Fault::NoMic] {
        let (model, _observed, _release) = model_emotion(None);
        let sink = Sink::default();
        let mut engine = Engine::new(mouth(), sink.clone(), move || (model, None), false);
        engine.event(audio::Event::Opened).unwrap();
        engine.event(audio::Event::Block(block(0, true))).unwrap();
        wait_for(|| {
            engine.poll().unwrap();
            sink.messages().contains(&Message::Laugh { on: true })
        });
        for advisory in [Fault::Silent, Fault::ModelBad, Fault::None] {
            engine.event(audio::Event::Fault(advisory)).unwrap();
            let messages = sink.messages();
            assert!(
                matches!(messages.iter().rev().find(|m| matches!(m, Message::Mouth { .. })), Some(Message::Mouth { open, .. }) if *open > 0.)
            );
            assert!(matches!(
                messages
                    .iter()
                    .rev()
                    .find(|m| matches!(m, Message::Laugh { .. })),
                Some(Message::Laugh { on: true })
            ));
        }
        engine.event(audio::Event::Fault(code)).unwrap();
        assert_quiet(&sink.messages());
    }
}
#[test]
fn late_pre_loss_replies_cannot_reopen_voice_even_after_reconnect() {
    let (model, observed, release) = model_emotion(Some(256));
    let sink = Sink::default();
    let mut engine = Engine::new(mouth(), sink.clone(), move || (model, None), false);
    engine.event(audio::Event::Opened).unwrap();
    engine.event(audio::Event::Block(block(0, true))).unwrap();
    assert_eq!(observed.recv_timeout(Duration::from_secs(1)).unwrap(), 0);
    wait_for(|| {
        engine.poll().unwrap();
        sink.messages().contains(&Message::Laugh { on: true })
    });
    engine.event(audio::Event::Block(block(256, true))).unwrap();
    assert_eq!(observed.recv_timeout(Duration::from_secs(1)).unwrap(), 256);
    engine.event(audio::Event::Block(block(512, true))).unwrap();
    engine.event(audio::Event::Fault(Fault::Lost)).unwrap();
    let loss = sink.messages().len();
    release.send(()).unwrap();
    assert_eq!(observed.recv_timeout(Duration::from_secs(1)).unwrap(), 512);
    engine.poll().unwrap();
    assert_quiet(&sink.messages());
    engine.event(audio::Event::Opened).unwrap();
    engine
        .event(audio::Event::Block(block(768, false)))
        .unwrap();
    assert_eq!(observed.recv_timeout(Duration::from_secs(1)).unwrap(), 768);
    engine.poll().unwrap();
    assert_quiet(&sink.messages());
    assert!(!sink.messages()[loss..].iter().any(|m| matches!(
        m,
        Message::Mood {
            mood: Mood::Hype,
            ..
        } | Message::Laugh { on: true }
    )));
    engine
        .event(audio::Event::Block(block(1024, true)))
        .unwrap();
    wait_for(|| {
        engine.poll().unwrap();
        sink.messages()[loss..].contains(&Message::Laugh { on: true })
    });
}
#[test]
fn wav_end_resets_voice_after_all_live_or_deferred_emotion_results() {
    for fast in [false, true] {
        let (model, observed, release) = model_emotion(Some(256));
        let sink = Sink::default();
        let mut engine = Engine::new(mouth(), sink.clone(), move || (model, None), fast);
        engine.event(audio::Event::Opened).unwrap();
        wait_for(|| {
            engine.poll().unwrap();
            engine.initialized()
        });
        engine.event(audio::Event::Block(block(0, true))).unwrap();
        assert_eq!(observed.recv_timeout(Duration::from_secs(1)).unwrap(), 0);
        engine.event(audio::Event::Block(block(256, true))).unwrap();
        assert_eq!(observed.recv_timeout(Duration::from_secs(1)).unwrap(), 256);
        engine.event(audio::Event::End).unwrap();
        assert!(
            matches!(sink.messages().iter().rev().find(|m| matches!(m, Message::Mouth { .. })), Some(Message::Mouth { open, .. }) if *open > 0.)
        );
        release.send(()).unwrap();
        wait_for(|| {
            engine.poll().unwrap();
            sink.messages()
                .iter()
                .any(|m| matches!(m, Message::Mouth { open: 0., .. }))
        });
        assert_quiet(&sink.messages());
        assert!(sink.messages().contains(&Message::Laugh { on: true }));
        let stopped = sink.messages().len();
        engine.event(audio::Event::Block(block(512, true))).unwrap();
        engine.poll().unwrap();
        assert_eq!(sink.messages().len(), stopped);
    }
}
#[test]
fn emotion_scores_are_clamped_at_output_and_the_engine_keeps_running() {
    let (mut model, observed, _release) = model_emotion(None);
    model.arousal = 1.3;
    model.valence = -1.4;
    let sink = Sink::default();
    let mut engine = Engine::new(mouth(), sink.clone(), move || (model, None), false);
    engine.event(audio::Event::Opened).unwrap();
    engine.event(audio::Event::Block(block(0, true))).unwrap();
    wait_for(|| {
        engine.poll().unwrap();
        sink.messages().contains(&Message::Mood {
            mood: Mood::Hype,
            level: 1.,
            arousal: 1.,
            valence: -1.,
        })
    });
    assert_eq!(observed.recv_timeout(Duration::from_secs(1)).unwrap(), 0);
    engine
        .event(audio::Event::Block(block(256, false)))
        .unwrap();
    assert_eq!(observed.recv_timeout(Duration::from_secs(1)).unwrap(), 256);
    engine.poll().unwrap();
    assert!(matches!(
        sink.messages()
            .iter()
            .rev()
            .find(|m| matches!(m, Message::Mouth { .. })),
        Some(Message::Mouth { open: 0., .. })
    ));
}

#[test]
fn model_mode_survives_source_faults_before_first_open_and_recovers() {
    for code in [Fault::NoMic, Fault::Busy, Fault::Denied, Fault::Lost] {
        let (model, _observed, _release) = model_emotion(None);
        let sink = Sink::default();
        let mut engine = Engine::new(mouth(), sink.clone(), move || (model, None), false);
        wait_for(|| {
            engine.poll().unwrap();
            engine.initialized()
        });
        assert!(sink.messages().is_empty());
        engine.event(audio::Event::Fault(code)).unwrap();
        assert_quiet(&sink.messages());
        assert!(
            !sink
                .messages()
                .iter()
                .any(|m| matches!(m, Message::Ready { .. }))
        );
        engine.event(audio::Event::Opened).unwrap();
        assert_eq!(
            sink.messages()
                .iter()
                .filter(|m| matches!(
                    m,
                    Message::Ready {
                        emotion: Mode::Model
                    }
                ))
                .count(),
            1
        );
        engine.event(audio::Event::Block(block(0, true))).unwrap();
        wait_for(|| {
            engine.poll().unwrap();
            sink.messages().contains(&Message::Laugh { on: true })
        });
        assert!(
            matches!(sink.messages().iter().rev().find(|m| matches!(m, Message::Mouth { .. })), Some(Message::Mouth { open, .. }) if *open > 0.)
        );
    }
}
