//! Local microphone and WAV input. Audio samples never leave this module except as blocks.
use crate::wire::{Fault, Mic};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rubato::{Fft, FixedSync, Resampler, audioadapter::Adapter};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const SAMPLE_RATE: u64 = 16000;
pub const BLOCK_SIZE: usize = 256;
const RETRY: Duration = Duration::from_secs(2);
const RING_SAMPLES: usize = 32768;
const INVALIDATED: u8 = 1;
const LOST: u8 = 2;
const BUSY: u8 = 3;
const DENIED: u8 = 4;

#[derive(Clone, Debug)]
pub struct Block {
    pub start: u64,
    pub samples: [f32; BLOCK_SIZE],
}
#[derive(Clone, Debug)]
pub enum Source {
    Mic(String),
    Wav(PathBuf),
}
#[derive(Clone, Debug)]
pub struct Options {
    pub source: Source,
    pub fast: bool,
}
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum Event {
    Opened,
    Block(Block),
    Fault(Fault),
    End,
}

pub struct Stream {
    pub events: Receiver<Event>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Do not join: some audio backends can be blocked inside an OS callback.
        self.worker.take();
    }
}

pub fn list_mics() -> Result<Vec<Mic>, Fault> {
    let host = cpal::default_host();
    let default_id = host
        .default_input_device()
        .and_then(|d| d.id().ok())
        .map(|id| id.to_string());
    let devices = host.input_devices().map_err(map_fault)?;
    let mut mics = Vec::new();
    for device in devices {
        let Ok(id) = device.id() else { continue };
        let id = id.to_string();
        let name = device
            .description()
            .map(|description| description.name().to_owned())
            .unwrap_or_else(|_| "Microphone".to_owned());
        let is_default = default_id.as_deref() == Some(id.as_str());
        if mics.iter().any(|mic: &Mic| mic.id == id) {
            continue;
        }
        mics.push(Mic {
            id,
            name,
            default: is_default,
        });
        if mics.len() == 32 {
            break;
        }
    }
    if !mics.iter().any(|mic| mic.default)
        && let Some(device) = host.default_input_device()
        && let (Ok(id), Ok(description)) = (device.id(), device.description())
    {
        let name = description.name().to_owned();
        mics.insert(
            0,
            Mic {
                id: id.to_string(),
                name,
                default: true,
            },
        );
        mics.truncate(32);
    }
    Ok(mics)
}

pub fn open(options: Options) -> Stream {
    let (tx, events) = mpsc::sync_channel(16);
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let worker = thread::Builder::new()
        .name("mope-voice-audio".into())
        .spawn(move || match options.source {
            Source::Wav(path) => run_wav(path, options.fast, &tx, &worker_stop),
            Source::Mic(id) => run_mic(id, &tx, &worker_stop),
        })
        .ok();
    Stream {
        events,
        stop,
        worker,
    }
}

fn run_mic(id: String, tx: &SyncSender<Event>, stop: &AtomicBool) {
    let mut session = CaptureSession::default();
    while !stop.load(Ordering::Acquire) {
        let host = cpal::default_host();
        // Keep CPAL's default handle intact so backends with a default-device monitor can
        // follow route changes. Specific IDs remain pinned and are resolved independently.
        let device = choose_device(
            &id,
            || host.default_input_device(),
            |requested| {
                requested
                    .parse::<cpal::DeviceId>()
                    .ok()
                    .and_then(|device_id| host.device_by_id(&device_id))
            },
        );
        let Some(device) = device else {
            session.fault(
                tx,
                if id == "default" {
                    Fault::NoMic
                } else {
                    Fault::Lost
                },
            );
            session.retry(stop);
            continue;
        };
        let opened_id = device.id().ok().map(|device_id| device_id.to_string());
        let config = match device.default_input_config() {
            Ok(config) => config,
            Err(error) => {
                session.fault(tx, map_fault(error));
                session.retry(stop);
                continue;
            }
        };
        let (producer, mut consumer) = rtrb::RingBuffer::<u64>::new(RING_SAMPLES);
        let signal = Arc::new(AtomicU8::new(0));
        let build = build_capture(&device, config, producer, Arc::clone(&signal));
        let stream = match build {
            Ok(stream) => stream,
            Err(error) => {
                session.fault(tx, map_fault(error));
                session.retry(stop);
                continue;
            }
        };
        if let Err(error) = stream.play() {
            session.fault(tx, map_fault(error));
            session.retry(stop);
            continue;
        }
        if !session.opened(tx) {
            return;
        }
        let rate = config.sample_rate() as usize;
        let channels = config.channels() as usize;
        let format = config.sample_format();
        let mut pipeline = match Pipeline::new(rate, channels, session.next_start) {
            Ok(pipeline) => pipeline,
            Err(_) => {
                session.fault(tx, Fault::Lost);
                session.retry(stop);
                continue;
            }
        };
        let mut silent_since = Instant::now();
        let mut is_silent = false;
        let mut last_default_check = Instant::now();
        loop {
            if stop.load(Ordering::Acquire) {
                return;
            }
            if session.recovering && session.fault(tx, Fault::None) {
                session.recovering = false;
            }
            match callback_action(signal.swap(0, Ordering::AcqRel)) {
                CaptureAction::Ignore => {}
                CaptureAction::Rebuild => break,
                CaptureAction::Fault(fault) => {
                    session.fault(tx, fault);
                    break;
                }
            }
            if id == "default" && last_default_check.elapsed() >= Duration::from_millis(250) {
                last_default_check = Instant::now();
                let current_id = cpal::default_host()
                    .default_input_device()
                    .and_then(|device| device.id().ok())
                    .map(|device_id| device_id.to_string());
                if default_changed(&id, opened_id.as_deref(), current_id.as_deref()) {
                    break;
                }
            }
            let mut samples = Vec::with_capacity(2048);
            while let Ok(sample) = consumer.pop() {
                samples.push(sample);
            }
            if !samples.is_empty() {
                if samples
                    .iter()
                    .any(|sample| decode_sample(*sample, format) != 0.0)
                {
                    silent_since = Instant::now();
                    if is_silent {
                        session.fault(tx, Fault::None);
                        is_silent = false;
                    }
                }
                pipeline.push_raw(&samples, channels, format, samples.len() / channels, tx);
            }
            if !is_silent && silent_since.elapsed() >= Duration::from_secs(3) {
                session.fault(tx, Fault::Silent);
                is_silent = true;
            }
            thread::sleep(Duration::from_millis(4));
        }
        drop(stream);
        if stop.load(Ordering::Acquire) {
            return;
        }
        session.next_start = pipeline.next_start();
        // A default device invalidation is expected on endpoint changes. Re-query it;
        // a specifically selected id is looked up again and is never replaced.
        session.retry(stop);
    }
}

fn build_capture(
    device: &cpal::Device,
    config: cpal::SupportedStreamConfig,
    mut producer: rtrb::Producer<u64>,
    signal: Arc<AtomicU8>,
) -> Result<cpal::Stream, cpal::Error> {
    let stream_config = config.config();
    let callback_signal = Arc::clone(&signal);
    let on_error = move |error: cpal::Error| {
        let action = callback_code(error.kind());
        if action != 0 {
            signal.store(action, Ordering::Release);
        }
    };
    let format = config.sample_format();
    let sample_size = format.sample_size();
    device.build_input_stream_raw(
        stream_config,
        format,
        move |data, _| {
            for bytes in data.bytes().chunks_exact(sample_size) {
                let mut raw = [0; 8];
                raw[..sample_size].copy_from_slice(bytes);
                if producer.push(u64::from_ne_bytes(raw)).is_err() {
                    callback_signal.store(LOST, Ordering::Release);
                    break;
                }
            }
        },
        on_error,
        Some(Duration::from_secs(1)),
    )
}

fn run_wav(path: PathBuf, fast: bool, tx: &SyncSender<Event>, stop: &AtomicBool) {
    let reader = match hound::WavReader::open(path) {
        Ok(reader) => reader,
        Err(_) => {
            let _ = tx.send(Event::Fault(Fault::Lost));
            return;
        }
    };
    let spec = reader.spec();
    if spec.channels == 0
        || spec.sample_rate == 0
        || !matches!(
            spec.sample_format,
            hound::SampleFormat::Int | hound::SampleFormat::Float
        )
    {
        let _ = tx.send(Event::Fault(Fault::Lost));
        return;
    }
    let mut pipeline = match Pipeline::new(spec.sample_rate as usize, spec.channels as usize, 0) {
        Ok(pipeline) => pipeline,
        Err(_) => {
            let _ = tx.send(Event::Fault(Fault::Lost));
            return;
        }
    };
    if tx.send(Event::Opened).is_err() {
        return;
    }
    let channels = spec.channels as usize;
    let mut mono = Vec::with_capacity(2048);
    let started = Instant::now();
    let mut frame = 0u64;
    if spec.sample_format == hound::SampleFormat::Float {
        for sample in reader.into_samples::<f32>() {
            if stop.load(Ordering::Acquire) {
                return;
            }
            let Ok(sample) = sample else {
                let _ = tx.send(Event::Fault(Fault::Lost));
                return;
            };
            mono.push(sample);
            if mono.len() == channels * 1024 {
                frame += 1024;
                pipeline.push_f32(&mono, channels, 1024, tx);
                mono.clear();
                if !pace(fast, started, frame, spec.sample_rate) {
                    return;
                }
            }
        }
    } else {
        for sample in reader.into_samples::<i32>() {
            if stop.load(Ordering::Acquire) {
                return;
            }
            let Ok(sample) = sample else {
                let _ = tx.send(Event::Fault(Fault::Lost));
                return;
            };
            mono.push(sample as f32 / 2f32.powi(spec.bits_per_sample as i32 - 1));
            if mono.len() == channels * 1024 {
                frame += 1024;
                pipeline.push_f32(&mono, channels, 1024, tx);
                mono.clear();
                if !pace(fast, started, frame, spec.sample_rate) {
                    return;
                }
            }
        }
    }
    // Pad the tail with silence to a complete resampler input chunk, then trim by duration.
    let real_frames = mono.len() / channels;
    if real_frames > 0 {
        let want = channels * 1024;
        mono.resize(want, 0.0);
        pipeline.push_f32(&mono, channels, real_frames, tx);
    }
    pipeline.finish(tx);
    let _ = tx.send(Event::End);
}

fn pace(fast: bool, started: Instant, frames: u64, rate: u32) -> bool {
    if fast {
        return true;
    }
    let deadline = started + Duration::from_secs_f64(frames as f64 / rate as f64);
    thread::sleep(deadline.saturating_duration_since(Instant::now()));
    true
}

struct Pipeline {
    resampler: Fft<f32>,
    input: Vec<Vec<f32>>,
    chunk: usize,
    input_rate: usize,
    source_frames: u64,
    out_samples: Vec<f32>,
    base_start: u64,
    block_start: u64,
    pending: Vec<f32>,
}
impl Pipeline {
    fn new(
        input_rate: usize,
        _channels: usize,
        start: u64,
    ) -> Result<Self, rubato::ResamplerConstructionError> {
        let resampler =
            Fft::<f32>::new(input_rate, SAMPLE_RATE as usize, 1024, 1, FixedSync::Input)?;
        let chunk = resampler.input_frames_next();
        Ok(Self {
            resampler,
            input: vec![vec![0.; chunk]],
            chunk,
            input_rate,
            source_frames: 0,
            out_samples: Vec::with_capacity(2048),
            base_start: start,
            block_start: start,
            pending: Vec::with_capacity(chunk * 2),
        })
    }
    fn push_raw(
        &mut self,
        samples: &[u64],
        channels: usize,
        format: cpal::SampleFormat,
        valid_frames: usize,
        tx: &SyncSender<Event>,
    ) {
        let mono = samples
            .chunks_exact(channels)
            .map(|frame| {
                frame
                    .iter()
                    .map(|value| decode_sample(*value, format))
                    .sum::<f32>()
                    / channels as f32
            })
            .collect::<Vec<_>>();
        self.push_mono(&mono, valid_frames, tx);
    }
    fn push_f32(
        &mut self,
        samples: &[f32],
        channels: usize,
        valid_frames: usize,
        tx: &SyncSender<Event>,
    ) {
        let mono = samples
            .chunks_exact(channels)
            .map(|frame| frame.iter().copied().sum::<f32>() / channels as f32)
            .collect::<Vec<_>>();
        self.push_mono(&mono, valid_frames, tx);
    }
    fn push_mono(&mut self, mono: &[f32], valid_frames: usize, tx: &SyncSender<Event>) {
        self.source_frames += valid_frames as u64;
        self.pending.extend_from_slice(mono);
        while self.pending.len() >= self.chunk {
            self.input[0].copy_from_slice(&self.pending[..self.chunk]);
            self.pending.drain(..self.chunk);
            let Ok(output) = self.resampler.process(
                &rubato::audioadapter_buffers::direct::SequentialSliceOfVecs::new(
                    &self.input,
                    1,
                    self.chunk,
                )
                .unwrap(),
                None,
            ) else {
                return;
            };
            let target = self.base_start as usize
                + ((self.source_frames as u128 * SAMPLE_RATE as u128) / self.input_rate as u128)
                    as usize;
            let already = self.block_start as usize + self.out_samples.len();
            let count = target.saturating_sub(already).min(output.frames());
            for i in 0..count {
                self.out_samples
                    .push(output.read_sample(0, i).unwrap_or(0.0).clamp(-1.0, 1.0));
            }
            self.emit_blocks(tx);
        }
    }
    fn emit_blocks(&mut self, tx: &SyncSender<Event>) {
        while self.out_samples.len() >= BLOCK_SIZE {
            let mut block = [0f32; BLOCK_SIZE];
            block.copy_from_slice(&self.out_samples[..BLOCK_SIZE]);
            self.out_samples.drain(..BLOCK_SIZE);
            let event = Event::Block(Block {
                start: self.block_start,
                samples: block,
            });
            self.block_start += BLOCK_SIZE as u64;
            if tx.send(event).is_err() {
                return;
            }
        }
    }
    fn finish(&mut self, tx: &SyncSender<Event>) {
        let target = self.base_start as usize
            + ((self.source_frames as u128 * SAMPLE_RATE as u128) / self.input_rate as u128)
                as usize;
        let end = target.div_ceil(BLOCK_SIZE) * BLOCK_SIZE;
        self.out_samples
            .resize(end.saturating_sub(self.block_start as usize), 0.0);
        self.emit_blocks(tx);
    }
    fn next_start(&self) -> u64 {
        let elapsed =
            ((self.source_frames as u128 * SAMPLE_RATE as u128) / self.input_rate as u128) as u64;
        let rounded = elapsed.div_ceil(BLOCK_SIZE as u64) * BLOCK_SIZE as u64;
        self.block_start
            .max(self.base_start.saturating_add(rounded))
    }
}

fn decode_sample(raw: u64, format: cpal::SampleFormat) -> f32 {
    match format {
        cpal::SampleFormat::I8 => raw as u8 as i8 as f32 / 128.0,
        cpal::SampleFormat::I16 => raw as u16 as i16 as f32 / 32768.0,
        cpal::SampleFormat::I24 => (raw as u32 as i32 as f32 / 8388608.0).clamp(-1.0, 1.0),
        cpal::SampleFormat::I32 => raw as u32 as i32 as f32 / 2147483648.0,
        cpal::SampleFormat::I64 => (raw as i64 as f64 / 9223372036854775808.0) as f32,
        cpal::SampleFormat::U8 => (raw as u8 as f32 - 128.0) / 128.0,
        cpal::SampleFormat::U16 => (raw as u16 as f32 - 32768.0) / 32768.0,
        cpal::SampleFormat::U24 => (raw as u32 as f32 - 8388608.0) / 8388608.0,
        cpal::SampleFormat::U32 => (raw as u32 as f64 - 2147483648.0) as f32 / 2147483648.0,
        cpal::SampleFormat::U64 => {
            ((raw as f64 - 9223372036854775808.0) / 9223372036854775808.0) as f32
        }
        cpal::SampleFormat::F32 => f32::from_bits(raw as u32),
        cpal::SampleFormat::F64 => f64::from_bits(raw) as f32,
        cpal::SampleFormat::DsdU8 => ((raw as u8).count_ones() as f32 - 4.0) / 4.0,
        cpal::SampleFormat::DsdU16 => ((raw as u16).count_ones() as f32 - 8.0) / 8.0,
        cpal::SampleFormat::DsdU32 => ((raw as u32).count_ones() as f32 - 16.0) / 16.0,
        _ => 0.0,
    }
}

fn map_fault(error: cpal::Error) -> Fault {
    fault_for_kind(error.kind())
}
fn fault_for_kind(kind: cpal::ErrorKind) -> Fault {
    match kind {
        cpal::ErrorKind::DeviceBusy => Fault::Busy,
        cpal::ErrorKind::PermissionDenied => Fault::Denied,
        cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated => Fault::Lost,
        _ => Fault::Lost,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureAction {
    Ignore,
    Rebuild,
    Fault(Fault),
}

fn callback_code(kind: cpal::ErrorKind) -> u8 {
    match kind {
        cpal::ErrorKind::StreamInvalidated => INVALIDATED,
        cpal::ErrorKind::DeviceNotAvailable => LOST,
        cpal::ErrorKind::DeviceBusy => BUSY,
        cpal::ErrorKind::PermissionDenied => DENIED,
        cpal::ErrorKind::Xrun
        | cpal::ErrorKind::DeviceChanged
        | cpal::ErrorKind::RealtimeDenied => 0,
        _ => LOST,
    }
}

fn callback_action(code: u8) -> CaptureAction {
    match code {
        INVALIDATED => CaptureAction::Rebuild,
        LOST => CaptureAction::Fault(Fault::Lost),
        BUSY => CaptureAction::Fault(Fault::Busy),
        DENIED => CaptureAction::Fault(Fault::Denied),
        _ => CaptureAction::Ignore,
    }
}

struct CaptureSession {
    next_start: u64,
    last_fault: Option<Fault>,
    recovering: bool,
    retry_delay: Duration,
}
impl Default for CaptureSession {
    fn default() -> Self {
        Self::with_retry(RETRY)
    }
}
impl CaptureSession {
    fn with_retry(retry_delay: Duration) -> Self {
        Self {
            next_start: 0,
            last_fault: None,
            recovering: false,
            retry_delay,
        }
    }
    fn opened(&mut self, tx: &SyncSender<Event>) -> bool {
        if tx.send(Event::Opened).is_err() {
            return false;
        }
        self.recovering = self.last_fault.is_some_and(|fault| fault != Fault::None);
        true
    }
    fn retry(&self, stop: &AtomicBool) {
        sleep_retry(stop, self.retry_delay);
    }
    fn fault(&mut self, tx: &SyncSender<Event>, fault: Fault) -> bool {
        if self.last_fault == Some(fault) {
            return true;
        }
        if tx.send(Event::Fault(fault)).is_ok() {
            self.last_fault = Some(fault);
            true
        } else {
            false
        }
    }
}

fn choose_device<T>(
    requested: &str,
    default: impl FnOnce() -> Option<T>,
    specific: impl FnOnce(&str) -> Option<T>,
) -> Option<T> {
    if requested == "default" {
        default()
    } else {
        specific(requested)
    }
}
fn default_changed(requested: &str, opened: Option<&str>, current: Option<&str>) -> bool {
    requested == "default" && opened.is_some() && opened != current
}
fn sleep_retry(stop: &AtomicBool, delay: Duration) {
    if delay.is_zero() {
        return;
    }
    for _ in 0..20 {
        if stop.load(Ordering::Acquire) {
            return;
        }
        thread::sleep(delay / 20);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct FakeHost {
        devices: RefCell<Vec<&'static str>>,
        default: Cell<Option<&'static str>>,
        next_fault: Cell<Option<Fault>>,
    }
    impl FakeHost {
        fn open(&self, requested: &str) -> Result<&'static str, Fault> {
            let device = choose_device(
                requested,
                || self.default.get(),
                |id| {
                    self.devices
                        .borrow()
                        .iter()
                        .copied()
                        .find(|candidate| *candidate == id)
                },
            )
            .ok_or(if requested == "default" {
                Fault::NoMic
            } else {
                Fault::Lost
            })?;
            if let Some(fault) = self.next_fault.take() {
                Err(fault)
            } else {
                Ok(device)
            }
        }
    }

    #[test]
    fn normalize_pcm_samples() {
        assert_eq!(decode_sample(0x8000, cpal::SampleFormat::I16), -1.0);
        assert_eq!(decode_sample(0x7fffff, cpal::SampleFormat::I24), 0.9999999);
    }

    #[test]
    fn fake_host_drives_loss_busy_recovery_default_change_and_pinned_choice() {
        let host = FakeHost {
            devices: RefCell::new(vec!["mic-a", "mic-b"]),
            default: Cell::new(Some("mic-a")),
            next_fault: Cell::new(None),
        };
        let (tx, rx) = mpsc::sync_channel(16);
        let mut session = CaptureSession::with_retry(Duration::ZERO);

        *host.devices.borrow_mut() = vec!["mic-b"];
        assert_eq!(host.open("mic-a"), Err(Fault::Lost));
        assert!(session.fault(&tx, Fault::Lost));
        assert!(matches!(rx.recv().unwrap(), Event::Fault(Fault::Lost)));
        *host.devices.borrow_mut() = vec!["mic-a", "mic-b"];
        assert_eq!(host.open("mic-a"), Ok("mic-a"));
        assert!(session.opened(&tx));
        assert!(matches!(rx.recv().unwrap(), Event::Opened));
        assert!(session.recovering);
        assert!(session.fault(&tx, Fault::None));
        assert!(matches!(rx.recv().unwrap(), Event::Fault(Fault::None)));

        host.next_fault.set(Some(Fault::Busy));
        assert_eq!(host.open("mic-a"), Err(Fault::Busy));
        assert!(session.fault(&tx, Fault::Busy));
        assert!(matches!(rx.recv().unwrap(), Event::Fault(Fault::Busy)));
        assert!(session.opened(&tx));
        assert!(matches!(rx.recv().unwrap(), Event::Opened));
        assert!(session.fault(&tx, Fault::None));
        assert!(matches!(rx.recv().unwrap(), Event::Fault(Fault::None)));

        assert_eq!(host.open("default"), Ok("mic-a"));
        let opened = host.open("default").unwrap();
        host.default.set(Some("mic-b"));
        assert_eq!(opened, "mic-a");
        assert!(default_changed("default", Some(opened), host.default.get()));
        assert!(!default_changed("mic-a", Some("mic-a"), host.default.get()));
        assert_eq!(host.open("mic-a"), Ok("mic-a"));
        *host.devices.borrow_mut() = vec!["mic-b"];
        assert_eq!(host.open("mic-a"), Err(Fault::Lost)); // Never switch to mic-b.

        for kind in [
            cpal::ErrorKind::Xrun,
            cpal::ErrorKind::DeviceChanged,
            cpal::ErrorKind::RealtimeDenied,
        ] {
            assert_eq!(callback_action(callback_code(kind)), CaptureAction::Ignore);
        }
        assert_eq!(
            callback_action(callback_code(cpal::ErrorKind::DeviceBusy)),
            CaptureAction::Fault(Fault::Busy)
        );
        assert_eq!(
            callback_action(callback_code(cpal::ErrorKind::PermissionDenied)),
            CaptureAction::Fault(Fault::Denied)
        );
        assert_eq!(
            callback_action(callback_code(cpal::ErrorKind::StreamInvalidated)),
            CaptureAction::Rebuild
        );
        assert!(session.fault(&tx, Fault::Silent));
        assert!(matches!(rx.recv().unwrap(), Event::Fault(Fault::Silent)));
        assert!(session.fault(&tx, Fault::None));
        assert!(matches!(rx.recv().unwrap(), Event::Fault(Fault::None)));
        session.retry(&AtomicBool::new(false));
    }

    #[test]
    fn fault_waits_for_queue_capacity_before_recording_it_as_sent() {
        let (tx, rx) = mpsc::sync_channel(1);
        let mut session = CaptureSession::with_retry(Duration::ZERO);
        tx.send(Event::Opened).unwrap();
        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            assert!(matches!(rx.recv().unwrap(), Event::Opened));
            assert!(matches!(rx.recv().unwrap(), Event::Fault(Fault::Lost)));
        });
        assert!(session.fault(&tx, Fault::Lost));
        reader.join().unwrap();
        assert_eq!(session.last_fault, Some(Fault::Lost));
    }

    #[test]
    fn block_clock_increases_across_reopened_pipelines() {
        let (tx, rx) = mpsc::sync_channel(64);
        let mut first = Pipeline::new(16_000, 1, 0).unwrap();
        let input = vec![0.1; first.chunk * 5];
        first.push_f32(&input, 1, input.len(), &tx);
        let events = rx.try_iter().collect::<Vec<_>>();
        assert!(!events.is_empty());
        let last_start = match events.last().unwrap() {
            Event::Block(block) => block.start,
            _ => panic!(),
        };
        let second_start = first.next_start();
        assert!(second_start > last_start);
        let mut second = Pipeline::new(16_000, 1, second_start).unwrap();
        let input = vec![0.1; second.chunk * 5];
        second.push_f32(&input, 1, input.len(), &tx);
        let first_after_reopen = rx.try_recv().unwrap();
        assert!(matches!(first_after_reopen, Event::Block(block) if block.start > last_start));
    }
}
