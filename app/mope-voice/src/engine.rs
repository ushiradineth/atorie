//! Single stdout/mouth owner and isolated emotion worker. No microphone APIs here.
use crate::{
    audio::{self},
    calib::Calibrator,
    emotion, mouth,
    wire::{Command, Message, Mode, Operation, Profile, Tune, Writer},
};
use std::{
    collections::VecDeque,
    io::{self, Write},
    sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError},
    thread,
    time::Duration,
};

enum Control {
    Tune(Tune),
    Block(Box<emotion::SpeechBlock>),
    Profile(Option<emotion::ProfilePart>),
    Fit {
        generation: u64,
        mouth: Option<Box<mouth::ProfilePart>>,
        talk: Vec<emotion::SpeechBlock>,
    },
}
enum Reply {
    Ready(Mode, Option<crate::wire::Fault>),
    State(u64, emotion::Output),
    Fit(u64, Option<Box<Profile>>),
}
/// Worker controls are reliable and processed before queued audio. Audio backlog is capped
/// at 256 blocks (4.096 s); newest blocks may be dropped if inference falls behind. Sample
/// offsets let the DSP notice gaps. Fast WAV replay uses the reliable ordered control
/// queue instead, preserving every block and tune boundary regardless of worker speed.
/// Neither path waits for emotion work on the mouth thread.
struct Worker {
    controls: Sender<Control>,
    blocks: SyncSender<emotion::SpeechBlock>,
    replies: Receiver<Reply>,
    fast: bool,
}
impl Worker {
    fn spawn<E: emotion::Processor + 'static>(
        factory: impl FnOnce() -> (E, Option<crate::wire::Fault>) + Send + 'static,
        fast: bool,
    ) -> Self {
        let (ct, cr) = mpsc::channel();
        let (bt, br) = mpsc::sync_channel::<emotion::SpeechBlock>(256);
        let (rt, rr) = mpsc::channel();
        thread::spawn(move || {
            let (mut processor, fault) = factory();
            processor.tune(&Tune::default());
            if rt.send(Reply::Ready(processor.mode(), fault)).is_err() {
                return;
            }
            let mut state = emotion::Output::default();
            loop {
                loop {
                    match cr.try_recv() {
                        Ok(Control::Tune(t)) => processor.tune(&t),
                        Ok(Control::Block(input)) => {
                            if !process_block(&mut processor, *input, &mut state, &rt) {
                                return;
                            }
                        }
                        Ok(Control::Profile(p)) => processor.load_profile(p.as_ref()),
                        Ok(Control::Fit {
                            generation,
                            mouth,
                            talk,
                        }) => {
                            let profile = mouth.and_then(|mouth| {
                                processor.fit_baseline(&talk).map(|emotion| {
                                    Box::new(Profile {
                                        version: 1,
                                        mouth: *mouth,
                                        emotion,
                                    })
                                })
                            });
                            if rt.send(Reply::Fit(generation, profile)).is_err() {
                                return;
                            }
                        }
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return,
                    }
                }
                match br.recv_timeout(Duration::from_millis(1)) {
                    Ok(input) => {
                        if !process_block(&mut processor, input, &mut state, &rt) {
                            return;
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Self {
            controls: ct,
            blocks: bt,
            replies: rr,
            fast,
        }
    }
}
fn process_block<E: emotion::Processor>(
    processor: &mut E,
    input: emotion::SpeechBlock,
    state: &mut emotion::Output,
    replies: &Sender<Reply>,
) -> bool {
    if let Some(output) = processor.process(&input.block, input.speech) {
        *state = output;
    }
    replies
        .send(Reply::State(
            input.block.start + audio::BLOCK_SIZE as u64,
            state.clone(),
        ))
        .is_ok()
}
/// Embeddable driver for deterministic fake-source tests. Call `event` in source order,
/// `command` in stdin order, and `poll` while waiting. Drop never joins a slow inference.
pub struct Engine<M, W> {
    mouth: M,
    writer: Writer<W>,
    worker: Worker,
    calib: Calibrator,
    at: u64,
    mode: Option<Mode>,
    opens: usize,
    finished: bool,
    deferred: VecDeque<Reply>,
}
impl<M: mouth::Processor, W: Write> Engine<M, W> {
    pub fn new<E: emotion::Processor + 'static>(
        mut mouth: M,
        sink: W,
        factory: impl FnOnce() -> (E, Option<crate::wire::Fault>) + Send + 'static,
        fast: bool,
    ) -> Self {
        mouth.tune(&Tune::default());
        Self {
            mouth,
            writer: Writer::new(sink, Mode::Basic),
            worker: Worker::spawn(factory, fast),
            calib: Calibrator::default(),
            at: 0,
            mode: None,
            opens: 0,
            finished: false,
            deferred: VecDeque::new(),
        }
    }
    /// Startup can wait for model loading before opening the source, without delaying
    /// any captured mouth blocks. EOF still terminates the binary during this wait.
    pub fn initialized(&self) -> bool {
        self.mode.is_some()
    }
    pub fn command(&mut self, command: Command) -> io::Result<()> {
        match command {
            Command::Tune { values } => {
                if !values.valid() {
                    return Ok(());
                }
                self.mouth.tune(&values);
                let _ = self.worker.controls.send(Control::Tune(values));
            }
            Command::Profile { data } => {
                if self.calib.load((*data).clone()) {
                    self.mouth.load_profile(Some(&data.mouth));
                    let _ = self
                        .worker
                        .controls
                        .send(Control::Profile(Some(data.emotion)));
                }
            }
            Command::Calibrate {
                op: Operation::Start,
            } => {
                let message = self.calib.start();
                self.writer.send(self.at, message)?;
            }
            Command::Calibrate {
                op: Operation::Cancel,
            } => self.calib.cancel(),
        }
        Ok(())
    }
    pub fn event(&mut self, event: audio::Event) -> io::Result<()> {
        self.poll()?;
        match event {
            audio::Event::Opened => {
                self.opens += 1;
                self.ready()?;
            }
            audio::Event::Fault(code) => {
                self.writer.send(self.at, Message::Fault { code })?;
            }
            audio::Event::End => {
                self.finished = true;
                self.poll()?;
            }
            audio::Event::Block(block) => {
                self.at = block.start + audio::BLOCK_SIZE as u64;
                let out = self.mouth.process(&block);
                self.writer.send(
                    self.at,
                    Message::Mouth {
                        open: out.open,
                        v: out.v,
                    },
                )?;
                self.writer.send(
                    self.at,
                    Message::Meter {
                        db: out.db,
                        noise: out.noise,
                        speech: out.speech,
                    },
                )?;
                let (progress, recording) = self.calib.push(&block, out.confirmed);
                if let Some(m) = progress {
                    self.writer.send(self.at, m)?;
                }
                if let Some(r) = recording {
                    let speech: Vec<_> = r
                        .talk
                        .iter()
                        .filter(|b| b.speech)
                        .map(|b| b.block.clone())
                        .collect();
                    let mut part = self.mouth.fit_range(&r.quiet, &speech);
                    if let Some(p) = part.as_mut() {
                        for (i, blocks) in r.vowels.iter().enumerate() {
                            match self.mouth.fit_vowel(i, blocks) {
                                Some(template) => p.vowels[i] = template,
                                None => {
                                    part = None;
                                    break;
                                }
                            }
                        }
                    }
                    let _ = self.worker.controls.send(Control::Fit {
                        generation: self.calib.generation(),
                        mouth: part.map(Box::new),
                        talk: r.talk,
                    });
                }
                let input = emotion::SpeechBlock {
                    block,
                    speech: out.confirmed,
                };
                if self.worker.fast {
                    let _ = self.worker.controls.send(Control::Block(Box::new(input)));
                } else {
                    let _ = self.worker.blocks.try_send(input);
                }
            }
        }
        Ok(())
    }
    fn ready(&mut self) -> io::Result<()> {
        if let Some(emotion) = self.mode {
            while self.opens > 0 {
                self.writer.send(self.at, Message::Ready { emotion })?;
                self.opens -= 1;
            }
        }
        Ok(())
    }
    fn emit_state(&mut self, at: u64, state: emotion::Output) -> io::Result<()> {
        self.writer.send(
            at,
            Message::Mood {
                mood: state.mood,
                level: state.level,
                arousal: state.arousal,
                valence: state.valence,
            },
        )?;
        if self.mode == Some(Mode::Model) {
            self.writer.send(at, Message::Laugh { on: state.laugh })?;
        }
        Ok(())
    }
    pub fn poll(&mut self) -> io::Result<()> {
        loop {
            let reply = if self.finished {
                self.deferred
                    .pop_front()
                    .or_else(|| self.worker.replies.try_recv().ok())
            } else {
                self.worker.replies.try_recv().ok()
            };
            let Some(reply) = reply else {
                break;
            };
            // Offline replay emits mouth/meter immediately, then emotion in source order
            // after EOF. This makes the complete stdout order independent of CPU scheduling.
            if self.worker.fast
                && !self.finished
                && matches!(reply, Reply::State(..) | Reply::Fit(..))
            {
                self.deferred.push_back(reply);
                continue;
            }
            match reply {
                Reply::Ready(mode, fault) => {
                    self.mode = Some(mode);
                    self.ready()?;
                    if let Some(code) = fault {
                        self.writer.send(self.at, Message::Fault { code })?;
                    }
                }
                Reply::State(at, output) => {
                    self.emit_state(at, output)?;
                }
                Reply::Fit(generation, candidate) => {
                    if let Some((message, profile)) =
                        self.calib.finish(generation, candidate.map(|p| *p))
                    {
                        self.writer.send(self.at, message)?;
                        if let Some(data) = profile {
                            self.mouth.load_profile(Some(&data.mouth));
                            let _ = self
                                .worker
                                .controls
                                .send(Control::Profile(Some(data.emotion.clone())));
                            self.writer.send(
                                self.at,
                                Message::Profile {
                                    data: Box::new(data),
                                },
                            )?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
    pub fn into_inner(self) -> W {
        self.writer.into_inner()
    }
}
