//! Local microphone and WAV input. Audio samples never leave this module except as blocks.
use crate::wire::{Fault, Mic};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rubato::{
    Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
    WindowFunction, audioadapter::Adapter,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const SAMPLE_RATE: u64 = 16000;
pub const BLOCK_SIZE: usize = 256;
const RETRY: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(4);
const DEFAULT_POLL: Duration = Duration::from_millis(100);
const REBUILD_WINDOW: Duration = Duration::from_secs(1);
const SILENT_AFTER: Duration = Duration::from_secs(3);
const RING_BYTES: usize = 131072;
const SIGNAL_INVALIDATED: u8 = 1;
const SIGNAL_UNAVAILABLE: u8 = 2;
const SIGNAL_BUSY: u8 = 3;
const SIGNAL_DENIED: u8 = 4;
const SIGNAL_XRUN: u8 = 5;
const SIGNAL_CHANGED: u8 = 6;
const SIGNAL_REALTIME_DENIED: u8 = 7;

/// One contiguous 16 ms block, mono f32 at 16 kHz, nominal sample range -1..1.
/// `start` is the first sample's offset from source start, monotonic across reconnects. It also reveals dropped blocks.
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
/// Opened is emitted on every successful (re)open, before any blocks; Fault(None)
/// clears a recovered fault. EOF ends WAV input. Faults contain no device or file text.
// Keep fixed blocks inline; boxing would allocate once per block in the producer.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum Event {
    Opened,
    Block(Block),
    Fault(Fault),
    End,
}

/// The engine only polls events. Implementations do capture/reconnect/real-time WAV pacing
/// on a producer thread. Drop must signal stop without joining a blocked OS callback.
/// `--fast` skips WAV pacing, without changing sample offsets or output.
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

struct Opened<H> {
    handle: H,
    spec: CaptureSpecOwned,
}
#[derive(Clone, Debug)]
struct CaptureSpecOwned {
    rate: usize,
    channels: usize,
    format: cpal::SampleFormat,
    sample_size: usize,
    id: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeviceEvent {
    Invalidated,
    Unavailable,
    Busy,
    Denied,
    Xrun,
    Changed,
    RealtimeDenied,
}
enum CaptureRead {
    Idle,
    /// Bytes from the ring, then `dropped` whole frames that the callback could not store.
    Bytes {
        bytes: Vec<u8>,
        dropped: u64,
    },
    Event(DeviceEvent),
}
trait MicBackend {
    type Handle;
    fn open(&mut self, requested: &str) -> Result<Opened<Self::Handle>, Fault>;
    fn read(&mut self, handle: &mut Self::Handle) -> CaptureRead;
    fn default_id(&mut self) -> Option<String>;
    fn now(&mut self) -> Duration;
    fn sleep(&mut self, duration: Duration);
}

struct CpalBackend {
    started: Instant,
}
struct CpalCapture {
    _stream: cpal::Stream,
    consumer: rtrb::Consumer<u8>,
    signal: Arc<AtomicU8>,
    dropped: Arc<AtomicU64>,
}
impl CpalBackend {
    fn new() -> Self {
        Self {
            started: Instant::now(),
        }
    }
}
impl MicBackend for CpalBackend {
    type Handle = CpalCapture;

    fn open(&mut self, requested: &str) -> Result<Opened<Self::Handle>, Fault> {
        let host = cpal::default_host();
        let device = choose_device(
            requested,
            || host.default_input_device(),
            |id| {
                id.parse::<cpal::DeviceId>()
                    .ok()
                    .and_then(|device_id| host.device_by_id(&device_id))
            },
        )
        .ok_or(if requested == "default" {
            Fault::NoMic
        } else {
            Fault::Lost
        })?;
        let id = device.id().map_err(map_fault)?.to_string();
        let config = device.default_input_config().map_err(map_fault)?;
        let spec = CaptureSpecOwned {
            rate: config.sample_rate() as usize,
            channels: config.channels() as usize,
            format: config.sample_format(),
            sample_size: config.sample_format().sample_size(),
            id,
        };
        let (producer, consumer) = rtrb::RingBuffer::<u8>::new(RING_BYTES);
        let signal = Arc::new(AtomicU8::new(0));
        let dropped = Arc::new(AtomicU64::new(0));
        let stream = build_capture(
            &device,
            config,
            producer,
            Arc::clone(&signal),
            Arc::clone(&dropped),
        )
        .map_err(map_fault)?;
        stream.play().map_err(map_fault)?;
        Ok(Opened {
            handle: CpalCapture {
                _stream: stream,
                consumer,
                signal,
                dropped,
            },
            spec,
        })
    }

    fn read(&mut self, handle: &mut Self::Handle) -> CaptureRead {
        let code = handle.signal.swap(0, Ordering::AcqRel);
        if code != 0 {
            let event = match code {
                SIGNAL_INVALIDATED => DeviceEvent::Invalidated,
                SIGNAL_UNAVAILABLE => DeviceEvent::Unavailable,
                SIGNAL_BUSY => DeviceEvent::Busy,
                SIGNAL_DENIED => DeviceEvent::Denied,
                SIGNAL_XRUN => DeviceEvent::Xrun,
                SIGNAL_CHANGED => DeviceEvent::Changed,
                SIGNAL_REALTIME_DENIED => DeviceEvent::RealtimeDenied,
                _ => DeviceEvent::Unavailable,
            };
            if !matches!(
                event,
                DeviceEvent::Xrun | DeviceEvent::Changed | DeviceEvent::RealtimeDenied
            ) {
                return CaptureRead::Event(event);
            }
        }
        let mut bytes = Vec::with_capacity(4096);
        while let Ok(byte) = handle.consumer.pop() {
            bytes.push(byte);
        }
        // Read after the pops. Frames counted here were dropped while the ring was full, so
        // the gap belongs after these bytes.
        let dropped = handle.dropped.swap(0, Ordering::AcqRel);
        if bytes.is_empty() && dropped == 0 {
            CaptureRead::Idle
        } else {
            CaptureRead::Bytes { bytes, dropped }
        }
    }

    fn default_id(&mut self) -> Option<String> {
        cpal::default_host()
            .default_input_device()
            .and_then(|device| device.id().ok())
            .map(|id| id.to_string())
    }

    fn now(&mut self) -> Duration {
        self.started.elapsed()
    }
    fn sleep(&mut self, duration: Duration) {
        thread::sleep(duration);
    }
}

/// List at most 32 input devices without opening a stream. Identifiers must be stable.
pub fn list_mics() -> Result<Vec<Mic>, Fault> {
    list_mics_from_host(&cpal::default_host())
}

fn list_mics_from_host(host: &cpal::Host) -> Result<Vec<Mic>, Fault> {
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

/// Start a source and return immediately.
pub fn open(options: Options) -> Stream {
    let (tx, events) = mpsc::sync_channel(16);
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let worker = thread::Builder::new()
        .name("atorie-voice-audio".into())
        .spawn(move || match options.source {
            Source::Wav(path) => run_wav(path, options.fast, &tx, &worker_stop),
            Source::Mic(id) => run_mic(&id, &tx, &worker_stop, &mut CpalBackend::new()),
        })
        .ok();
    Stream {
        events,
        stop,
        worker,
    }
}

/// Why a stream stopped running.
enum Session {
    /// The device changed or was invalidated: reopen at once.
    Rebuild,
    /// The device failed: report the fault, then wait `RETRY` before reopening.
    Failed(Fault),
}

/// The capture loop. `requested` is "default" or a stable device id. A pinned id is
/// never swapped for another device. Tests drive this same function with a fake backend.
fn run_mic<B: MicBackend>(
    requested: &str,
    tx: &SyncSender<Event>,
    stop: &AtomicBool,
    backend: &mut B,
) {
    let mut report = Reporter::default();
    let mut last_rebuild: Option<Duration> = None;
    while !stop.load(Ordering::Acquire) {
        let mut opened = match backend.open(requested) {
            Ok(opened) => opened,
            Err(fault) => {
                if !report.fault(tx, fault) {
                    return;
                }
                backend.sleep(RETRY);
                continue;
            }
        };
        let mut pipeline = match Pipeline::new(opened.spec.rate, report.next_start) {
            Ok(pipeline) => pipeline,
            Err(_) => {
                if !report.fault(tx, Fault::Lost) {
                    return;
                }
                backend.sleep(RETRY);
                continue;
            }
        };
        if tx.send(Event::Opened).is_err() {
            return;
        }
        if report.last_fault.is_some_and(|fault| fault != Fault::None)
            && !report.fault(tx, Fault::None)
        {
            return;
        }
        let mut frames = FrameAssembler::default();
        let mut silent_since = backend.now();
        let mut is_silent = false;
        let mut next_default_check = backend.now();
        let session = loop {
            if stop.load(Ordering::Acquire) {
                return;
            }
            if requested == "default" && backend.now() >= next_default_check {
                next_default_check = backend.now() + DEFAULT_POLL;
                if default_changed(requested, &opened.spec.id, backend.default_id().as_deref()) {
                    break Session::Rebuild;
                }
            }
            match backend.read(&mut opened.handle) {
                CaptureRead::Idle => {}
                CaptureRead::Event(event) => match event {
                    DeviceEvent::Xrun | DeviceEvent::Changed | DeviceEvent::RealtimeDenied => {}
                    DeviceEvent::Invalidated => break Session::Rebuild,
                    DeviceEvent::Unavailable => break Session::Failed(Fault::Lost),
                    DeviceEvent::Busy => break Session::Failed(Fault::Busy),
                    DeviceEvent::Denied => break Session::Failed(Fault::Denied),
                },
                CaptureRead::Bytes { bytes, dropped } => {
                    let decoded = frames.push(
                        &bytes,
                        opened.spec.sample_size,
                        opened.spec.channels,
                        opened.spec.format,
                    );
                    if decoded.audible {
                        silent_since = backend.now();
                        if is_silent {
                            is_silent = false;
                            if !report.fault(tx, Fault::None) {
                                return;
                            }
                        }
                    }
                    pipeline.push_mono(&decoded.mono, decoded.mono.len(), tx);
                    if dropped > 0 && pipeline.skip(dropped).is_err() {
                        break Session::Failed(Fault::Lost);
                    }
                }
            }
            if !is_silent && backend.now().saturating_sub(silent_since) >= SILENT_AFTER {
                is_silent = true;
                if !report.fault(tx, Fault::Silent) {
                    return;
                }
            }
            backend.sleep(POLL);
        };
        if stop.load(Ordering::Acquire) {
            return;
        }
        report.next_start = pipeline.next_start();
        drop(opened);
        match session {
            Session::Rebuild => {
                // A first rebuild happens at once. A repeat within the window waits and
                // reports `lost`, so a device that keeps invalidating cannot cause a tight loop.
                let now = backend.now();
                let repeated = last_rebuild
                    .is_some_and(|previous| now.saturating_sub(previous) < REBUILD_WINDOW);
                last_rebuild = Some(now);
                if repeated {
                    if !report.fault(tx, Fault::Lost) {
                        return;
                    }
                    backend.sleep(RETRY);
                }
            }
            Session::Failed(fault) => {
                if !report.fault(tx, fault) {
                    return;
                }
                backend.sleep(RETRY);
            }
        }
    }
}

fn build_capture(
    device: &cpal::Device,
    config: cpal::SupportedStreamConfig,
    mut producer: rtrb::Producer<u8>,
    signal: Arc<AtomicU8>,
    dropped: Arc<AtomicU64>,
) -> Result<cpal::Stream, cpal::Error> {
    let format = config.sample_format();
    let frame_bytes = config.channels() as usize * format.sample_size();
    let stream_config = config.config();
    let on_error = move |error: cpal::Error| {
        let action = error_signal(&error);
        if action != 0 {
            signal.store(action, Ordering::Release);
        }
    };
    device.build_input_stream_raw(
        stream_config,
        format,
        move |data, _| {
            capture_callback(&mut producer, data.bytes(), frame_bytes, &dropped);
        },
        on_error,
        Some(Duration::from_secs(1)),
    )
}

/// Runs inside the audio callback: no allocation, locks or printing. It copies only whole
/// frames. If the ring has no room for the whole buffer, the buffer is dropped entirely, so the
/// bytes the reader sees stay frame-aligned, and the dropped frame count goes into `dropped`.
fn capture_callback(
    producer: &mut rtrb::Producer<u8>,
    data: &[u8],
    frame_bytes: usize,
    dropped: &AtomicU64,
) {
    let whole = data.len() / frame_bytes * frame_bytes;
    if producer.slots() < whole {
        dropped.fetch_add((whole / frame_bytes) as u64, Ordering::Relaxed);
        return;
    }
    for byte in &data[..whole] {
        let _ = producer.push(*byte);
    }
}

/// How a WAV source ended.
enum WavEnd {
    Finished,
    Stopped,
    Unreadable,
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
    let mut pipeline = match Pipeline::new(spec.sample_rate as usize, 0) {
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
    let rate = spec.sample_rate;
    let end = if spec.sample_format == hound::SampleFormat::Float {
        let samples = reader
            .into_samples::<f32>()
            .map(|sample| sample.map_err(|_| ()));
        play_wav(samples, channels, rate, fast, &mut pipeline, tx, stop)
    } else {
        let scale = 2f32.powi(spec.bits_per_sample as i32 - 1);
        let samples = reader
            .into_samples::<i32>()
            .map(|sample| sample.map(|value| value as f32 / scale).map_err(|_| ()));
        play_wav(samples, channels, rate, fast, &mut pipeline, tx, stop)
    };
    match end {
        WavEnd::Stopped => {}
        WavEnd::Unreadable => {
            let _ = tx.send(Event::Fault(Fault::Lost));
        }
        WavEnd::Finished => {
            pipeline.finish(tx);
            let _ = tx.send(Event::End);
        }
    }
}

/// Feeds decoded samples in 10 ms steps. Each step is released when it would have been
/// recorded, so blocks arrive as a mic's do. With `fast`, steps go at once; offsets are the same.
fn play_wav(
    samples: impl Iterator<Item = Result<f32, ()>>,
    channels: usize,
    rate: u32,
    fast: bool,
    pipeline: &mut Pipeline,
    tx: &SyncSender<Event>,
    stop: &AtomicBool,
) -> WavEnd {
    let step_frames = (rate as usize / 100).max(1);
    let step = channels * step_frames;
    let started = Instant::now();
    let mut frames = 0u64;
    let mut chunk = Vec::with_capacity(step);
    for sample in samples {
        if stop.load(Ordering::Acquire) {
            return WavEnd::Stopped;
        }
        let Ok(sample) = sample else {
            return WavEnd::Unreadable;
        };
        chunk.push(sample);
        if chunk.len() == step {
            frames += step_frames as u64;
            if !pace(fast, started, frames, rate, stop) {
                return WavEnd::Stopped;
            }
            pipeline.push_f32(&chunk, channels, step_frames, tx);
            chunk.clear();
        }
    }
    // The last partial step: wait for its real length, then pad it to a full resampler chunk.
    let real_frames = chunk.len() / channels;
    if real_frames > 0 {
        frames += real_frames as u64;
        if !pace(fast, started, frames, rate, stop) {
            return WavEnd::Stopped;
        }
        chunk.resize(step, 0.0);
        pipeline.push_f32(&chunk, channels, real_frames, tx);
    }
    WavEnd::Finished
}

/// Waits until `frames` frames of real time have passed since `started`. Returns false if
/// stop was requested. Sleeps in short slices so a stop is seen quickly.
fn pace(fast: bool, started: Instant, frames: u64, rate: u32, stop: &AtomicBool) -> bool {
    if fast {
        return true;
    }
    let deadline = started + Duration::from_secs_f64(frames as f64 / rate as f64);
    loop {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        thread::sleep(left.min(Duration::from_millis(20)));
    }
}

struct Pipeline {
    resampler: Option<Async<f32>>,
    input: Vec<Vec<f32>>,
    chunk: usize,
    input_rate: usize,
    source_frames: u64,
    processed_frames: u64,
    out_samples: Vec<f32>,
    base_start: u64,
    block_start: u64,
    pending: Vec<f32>,
}
impl Pipeline {
    fn new(input_rate: usize, start: u64) -> Result<Self, rubato::ResamplerConstructionError> {
        let chunk = (input_rate / 100).max(1);
        let resampler = if input_rate == SAMPLE_RATE as usize {
            None
        } else {
            Some(Async::<f32>::new_sinc(
                SAMPLE_RATE as f64 / input_rate as f64,
                1.0,
                &SincInterpolationParameters {
                    // 128 taps: at 48 kHz, 6 kHz passes and 10 kHz is removed before it can fold into 6 kHz.
                    sinc_len: 128,
                    f_cutoff: Some(0.95),
                    interpolation: SincInterpolationType::Cubic,
                    oversampling_factor: 128,
                    window: WindowFunction::BlackmanHarris2,
                },
                chunk,
                1,
                FixedAsync::Input,
            )?)
        };
        Ok(Self {
            resampler,
            input: vec![vec![0.; chunk]],
            chunk,
            input_rate,
            source_frames: 0,
            processed_frames: 0,
            out_samples: Vec::with_capacity(2048),
            base_start: start,
            block_start: start,
            pending: Vec::with_capacity(chunk * 2),
        })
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
            self.process_chunk(tx);
        }
    }
    fn process_chunk(&mut self, tx: &SyncSender<Event>) {
        let processed = self.processed_frames + self.chunk as u64;
        let valid_processed = processed.min(self.source_frames);
        let target = self.base_start as usize
            + ((valid_processed as u128 * SAMPLE_RATE as u128) / self.input_rate as u128) as usize;
        let already = self.block_start as usize + self.out_samples.len();
        if let Some(resampler) = &mut self.resampler {
            let Ok(output) = resampler.process(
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
            let count = target.saturating_sub(already).min(output.frames());
            for i in 0..count {
                let sample = output.read_sample(0, i).unwrap_or(0.0);
                self.out_samples.push(if sample.is_finite() {
                    sample.clamp(-1.0, 1.0)
                } else {
                    0.0
                });
            }
        } else {
            let count = target
                .saturating_sub(already)
                .min(valid_processed.saturating_sub(self.processed_frames) as usize);
            self.out_samples.extend_from_slice(&self.input[0][..count]);
        }
        self.processed_frames = processed;
        self.emit_blocks(tx);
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
        if !self.pending.is_empty() {
            self.pending.resize(self.chunk, 0.0);
            self.input[0].copy_from_slice(&self.pending[..self.chunk]);
            self.pending.clear();
            self.process_chunk(tx);
        }
        let target = self.base_start as usize
            + ((self.source_frames as u128 * SAMPLE_RATE as u128) / self.input_rate as u128)
                as usize;
        let end = target.div_ceil(BLOCK_SIZE) * BLOCK_SIZE;
        self.out_samples
            .resize(end.saturating_sub(self.block_start as usize), 0.0);
        self.emit_blocks(tx);
    }
    /// Ends the audio before a gap of `frames` input frames that were never captured. The
    /// partial block is discarded, so no block joins audio across the gap. The clock moves past
    /// the gap, rounded up to a block boundary, and the resampler starts fresh.
    fn skip(&mut self, frames: u64) -> Result<(), rubato::ResamplerConstructionError> {
        let lost = (frames as u128 * SAMPLE_RATE as u128).div_ceil(self.input_rate as u128) as u64;
        let resume = self.next_start() + lost.div_ceil(BLOCK_SIZE as u64) * BLOCK_SIZE as u64;
        *self = Pipeline::new(self.input_rate, resume)?;
        Ok(())
    }
    fn next_start(&self) -> u64 {
        let elapsed =
            ((self.source_frames as u128 * SAMPLE_RATE as u128) / self.input_rate as u128) as u64;
        let rounded = elapsed.div_ceil(BLOCK_SIZE as u64) * BLOCK_SIZE as u64;
        self.block_start
            .max(self.base_start.saturating_add(rounded))
    }
}

#[derive(Default)]
struct FrameAssembler {
    bytes: Vec<u8>,
}
struct DecodedFrames {
    mono: Vec<f32>,
    audible: bool,
}
impl FrameAssembler {
    fn push(
        &mut self,
        bytes: &[u8],
        sample_size: usize,
        channels: usize,
        format: cpal::SampleFormat,
    ) -> DecodedFrames {
        self.bytes.extend_from_slice(bytes);
        let frame_size = sample_size * channels;
        let complete_bytes = self.bytes.len() / frame_size * frame_size;
        let mut mono = Vec::with_capacity(complete_bytes / frame_size);
        let mut audible = false;
        for frame in self.bytes[..complete_bytes].chunks_exact(frame_size) {
            let mut sum = 0.0;
            for sample in frame.chunks_exact(sample_size) {
                let mut raw = [0; 8];
                raw[..sample_size].copy_from_slice(sample);
                let value = decode_sample(u64::from_ne_bytes(raw), format);
                audible |= value != 0.0;
                sum += value;
            }
            mono.push(sum / channels as f32);
        }
        self.bytes.drain(..complete_bytes);
        DecodedFrames { mono, audible }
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

/// E_ACCESSDENIED (0x80070005). cpal 0.18.2's WASAPI backend has no access-denied kind: it
/// reports this HRESULT as `BackendError`, and the text keeps it as "(os error N)" from
/// `io::Error::from_raw_os_error` (windows-result 0.4.1). We match the code, not the localized
/// words. Found by reading cpal and windows-result source; NOT run on real Windows hardware.
const ACCESS_DENIED_CODE: &str = "(os error -2147024891)";

/// The fault or callback signal for a cpal error. Allocates nothing, so it is safe in the
/// stream error callback.
fn is_access_denied(error: &cpal::Error) -> bool {
    error.kind() == cpal::ErrorKind::BackendError
        && error
            .message()
            .is_some_and(|message| message.contains(ACCESS_DENIED_CODE))
}

fn map_fault(error: cpal::Error) -> Fault {
    if is_access_denied(&error) {
        Fault::Denied
    } else {
        fault_for_kind(error.kind())
    }
}
fn fault_for_kind(kind: cpal::ErrorKind) -> Fault {
    match kind {
        cpal::ErrorKind::DeviceBusy => Fault::Busy,
        cpal::ErrorKind::PermissionDenied => Fault::Denied,
        cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated => Fault::Lost,
        _ => Fault::Lost,
    }
}

fn error_signal(error: &cpal::Error) -> u8 {
    if is_access_denied(error) {
        return SIGNAL_DENIED;
    }
    callback_code(error.kind())
}

fn callback_code(kind: cpal::ErrorKind) -> u8 {
    match kind {
        cpal::ErrorKind::StreamInvalidated => SIGNAL_INVALIDATED,
        cpal::ErrorKind::DeviceNotAvailable => SIGNAL_UNAVAILABLE,
        cpal::ErrorKind::DeviceBusy => SIGNAL_BUSY,
        cpal::ErrorKind::PermissionDenied => SIGNAL_DENIED,
        cpal::ErrorKind::Xrun => SIGNAL_XRUN,
        cpal::ErrorKind::DeviceChanged => SIGNAL_CHANGED,
        cpal::ErrorKind::RealtimeDenied => SIGNAL_REALTIME_DENIED,
        _ => SIGNAL_UNAVAILABLE,
    }
}

/// Tracks what the loop has reported, so a fault is sent once and a clear is sent once.
#[derive(Default)]
struct Reporter {
    next_start: u64,
    last_fault: Option<Fault>,
}
impl Reporter {
    /// Sends `fault` unless it is the one already reported. Returns false when the receiver is gone.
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
/// True when a stream opened on "default" no longer matches the system default.
fn default_changed(requested: &str, opened: &str, current: Option<&str>) -> bool {
    requested == "default" && current != Some(opened)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// A change the fake device makes when simulated time reaches its entry.
    #[derive(Clone)]
    enum Change {
        Default(Option<String>),
        Devices(Vec<String>),
    }
    struct Read {
        after: Duration,
        value: CaptureRead,
    }
    /// One open attempt: a driver error, or a stream that yields these reads.
    enum Attempt {
        Stream(Vec<Read>),
        Fail(Fault),
    }
    struct FakeCapture {
        reads: VecDeque<Read>,
    }
    struct FakeHost {
        devices: Vec<String>,
        default: Option<String>,
        attempts: VecDeque<Attempt>,
        schedule: Vec<(Duration, Change)>,
        now: Duration,
        sleeps: Vec<Duration>,
        opened_ids: Vec<String>,
        stop: Arc<AtomicBool>,
    }
    impl FakeHost {
        fn new(devices: &[&str], default: Option<&str>, attempts: Vec<Attempt>) -> Self {
            Self {
                devices: devices.iter().map(|id| (*id).to_owned()).collect(),
                default: default.map(str::to_owned),
                attempts: attempts.into(),
                schedule: Vec::new(),
                now: Duration::ZERO,
                sleeps: Vec::new(),
                opened_ids: Vec::new(),
                stop: Arc::new(AtomicBool::new(false)),
            }
        }
        fn at(mut self, time: Duration, change: Change) -> Self {
            self.schedule.push((time, change));
            self
        }
        fn advance(&mut self, by: Duration) {
            self.now += by;
            let now = self.now;
            let mut due = Vec::new();
            self.schedule.retain(|(at, change)| {
                if *at <= now {
                    due.push(change.clone());
                    false
                } else {
                    true
                }
            });
            for change in due {
                match change {
                    Change::Default(id) => self.default = id,
                    Change::Devices(list) => self.devices = list,
                }
            }
        }
    }
    impl MicBackend for FakeHost {
        type Handle = FakeCapture;
        fn open(&mut self, requested: &str) -> Result<Opened<FakeCapture>, Fault> {
            let chosen = if requested == "default" {
                self.default.clone()
            } else {
                Some(requested.to_owned())
            };
            let chosen = match chosen {
                Some(id) if self.devices.contains(&id) => id,
                _ => {
                    return Err(if requested == "default" {
                        Fault::NoMic
                    } else {
                        Fault::Lost
                    });
                }
            };
            let Some(attempt) = self.attempts.pop_front() else {
                self.stop.store(true, Ordering::Release);
                return Err(Fault::Lost);
            };
            match attempt {
                Attempt::Fail(fault) => Err(fault),
                Attempt::Stream(reads) => {
                    self.opened_ids.push(chosen.clone());
                    Ok(Opened {
                        handle: FakeCapture {
                            reads: reads.into(),
                        },
                        spec: spec(&chosen),
                    })
                }
            }
        }
        fn read(&mut self, handle: &mut FakeCapture) -> CaptureRead {
            let Some(read) = handle.reads.pop_front() else {
                self.stop.store(true, Ordering::Release);
                return CaptureRead::Idle;
            };
            self.advance(read.after);
            read.value
        }
        fn default_id(&mut self) -> Option<String> {
            self.default.clone()
        }
        fn now(&mut self) -> Duration {
            self.now
        }
        fn sleep(&mut self, duration: Duration) {
            self.sleeps.push(duration);
            self.advance(duration);
        }
    }

    fn spec(id: &str) -> CaptureSpecOwned {
        CaptureSpecOwned {
            rate: 16_000,
            channels: 1,
            format: cpal::SampleFormat::F32,
            sample_size: 4,
            id: id.to_owned(),
        }
    }
    fn now_read(value: CaptureRead) -> Read {
        Read {
            after: Duration::ZERO,
            value,
        }
    }
    fn after(time: Duration, value: CaptureRead) -> Read {
        Read { after: time, value }
    }
    /// 640 samples (four 10 ms chunks, two blocks) of a constant, audible level.
    fn tone() -> CaptureRead {
        CaptureRead::Bytes {
            bytes: vec![0.5f32; 640]
                .iter()
                .flat_map(|v| v.to_ne_bytes())
                .collect(),
            dropped: 0,
        }
    }
    fn silence(samples: usize) -> CaptureRead {
        CaptureRead::Bytes {
            bytes: vec![0u8; samples * 4],
            dropped: 0,
        }
    }
    /// The 640-sample tone, with `dropped` frames lost after it.
    fn tone_then_drop(dropped: u64) -> CaptureRead {
        CaptureRead::Bytes {
            bytes: vec![0.5f32; 640]
                .iter()
                .flat_map(|v| v.to_ne_bytes())
                .collect(),
            dropped,
        }
    }
    /// Runs the real loop against the fake and returns everything it sent.
    fn run(requested: &str, host: &mut FakeHost) -> Vec<Event> {
        let (tx, rx) = mpsc::sync_channel(4096);
        let stop = Arc::clone(&host.stop);
        run_mic(requested, &tx, &stop, host);
        rx.try_iter().collect()
    }
    fn trace(events: &[Event]) -> Vec<String> {
        events
            .iter()
            .map(|event| match event {
                Event::Opened => "opened".to_owned(),
                Event::Fault(fault) => format!("fault:{fault:?}"),
                Event::Block(block) => format!("block:{}", block.start),
                Event::End => "end".to_owned(),
            })
            .collect()
    }
    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn normalize_pcm_samples() {
        assert_eq!(decode_sample(0x8000, cpal::SampleFormat::I16), -1.0);
        assert_eq!(decode_sample(0x7fffff, cpal::SampleFormat::I24), 0.9999999);
    }

    #[test]
    fn open_failures_are_reported_retried_and_cleared() {
        for fault in [Fault::Lost, Fault::Busy, Fault::Denied] {
            let mut host = FakeHost::new(
                &["mic-a"],
                Some("mic-a"),
                vec![
                    Attempt::Fail(fault),
                    Attempt::Stream(vec![now_read(tone())]),
                ],
            );
            let events = run("mic-a", &mut host);
            let mut want = vec![format!("fault:{fault:?}")];
            want.extend(words(&["opened", "fault:None", "block:0", "block:256"]));
            assert_eq!(trace(&events), want);
            assert_eq!(host.sleeps.first(), Some(&RETRY));
        }
    }

    #[test]
    fn missing_default_mic_is_nomic_until_one_appears() {
        let mut host = FakeHost::new(
            &["mic-a"],
            None,
            vec![Attempt::Stream(vec![now_read(tone())])],
        )
        .at(RETRY, Change::Default(Some("mic-a".to_owned())));
        let events = run("default", &mut host);
        assert_eq!(
            trace(&events),
            words(&[
                "fault:NoMic",
                "opened",
                "fault:None",
                "block:0",
                "block:256"
            ])
        );
        assert_eq!(host.sleeps.first(), Some(&RETRY));
    }

    #[test]
    fn unplugged_pinned_mic_waits_and_never_switches() {
        let mut host = FakeHost::new(
            &["mic-a", "mic-b"],
            Some("mic-b"),
            vec![
                Attempt::Stream(vec![
                    now_read(tone()),
                    now_read(CaptureRead::Event(DeviceEvent::Unavailable)),
                ]),
                Attempt::Stream(vec![now_read(tone())]),
            ],
        )
        .at(
            Duration::from_secs(1),
            Change::Devices(vec!["mic-b".to_owned()]),
        )
        .at(
            Duration::from_secs(5),
            Change::Devices(vec!["mic-a".to_owned(), "mic-b".to_owned()]),
        );
        let events = run("mic-a", &mut host);
        assert_eq!(
            trace(&events),
            words(&[
                "opened",
                "block:0",
                "block:256",
                "fault:Lost",
                "opened",
                "fault:None",
                "block:768",
                "block:1024",
            ])
        );
        assert_eq!(host.opened_ids, vec!["mic-a", "mic-a"]);
        assert!(host.now >= Duration::from_secs(6));
    }

    #[test]
    fn default_change_rebuilds_at_once_without_a_retry_wait() {
        let mut host = FakeHost::new(
            &["mic-a", "mic-b"],
            Some("mic-a"),
            vec![
                Attempt::Stream(vec![after(Duration::from_millis(100), CaptureRead::Idle)]),
                Attempt::Stream(vec![now_read(tone())]),
            ],
        )
        .at(
            Duration::from_millis(100),
            Change::Default(Some("mic-b".to_owned())),
        );
        let events = run("default", &mut host);
        assert_eq!(
            trace(&events),
            words(&["opened", "opened", "block:0", "block:256"])
        );
        assert_eq!(host.opened_ids, vec!["mic-a", "mic-b"]);
        assert!(!host.sleeps.contains(&RETRY));
        assert!(host.now < RETRY);
    }

    #[test]
    fn repeated_invalidation_waits_and_reports_lost() {
        let invalidated = || now_read(CaptureRead::Event(DeviceEvent::Invalidated));
        let mut host = FakeHost::new(
            &["mic-a"],
            Some("mic-a"),
            vec![
                Attempt::Stream(vec![invalidated()]),
                Attempt::Stream(vec![invalidated()]),
                Attempt::Stream(vec![now_read(tone())]),
            ],
        );
        let events = run("mic-a", &mut host);
        assert_eq!(
            trace(&events),
            words(&[
                "opened",
                "opened",
                "fault:Lost",
                "opened",
                "fault:None",
                "block:0",
                "block:256",
            ])
        );
        assert_eq!(host.sleeps.iter().filter(|d| **d == RETRY).count(), 1);
    }

    #[test]
    fn silence_is_reported_after_three_seconds_and_clears_on_sound() {
        let mut host = FakeHost::new(
            &["mic-a"],
            Some("mic-a"),
            vec![Attempt::Stream(vec![
                after(Duration::from_millis(3_100), silence(640)),
                now_read(CaptureRead::Event(DeviceEvent::Xrun)),
                now_read(tone()),
            ])],
        );
        let events = run("mic-a", &mut host);
        assert_eq!(
            trace(&events),
            words(&[
                "opened",
                "block:0",
                "block:256",
                "fault:Silent",
                "fault:None",
                "block:512",
                "block:768",
                "block:1024",
            ])
        );
    }

    #[test]
    fn callback_drops_a_whole_buffer_when_the_ring_is_full() {
        let (mut producer, mut consumer) = rtrb::RingBuffer::<u8>::new(12);
        let dropped = AtomicU64::new(0);
        capture_callback(&mut producer, &[1, 2, 3, 4, 5, 6, 7, 8], 4, &dropped);
        // 8 bytes do not fit in the 4 free slots: nothing from this buffer is kept, and both frames count.
        capture_callback(&mut producer, &[9; 8], 4, &dropped);
        assert_eq!(dropped.load(Ordering::Relaxed), 2);
        // 6 bytes are one whole 4-byte frame plus a partial frame, which is dropped without counting.
        capture_callback(&mut producer, &[10, 11, 12, 13, 14, 15], 4, &dropped);
        assert_eq!(dropped.load(Ordering::Relaxed), 2);
        let kept: Vec<u8> = std::iter::from_fn(|| consumer.pop().ok()).collect();
        assert_eq!(kept, vec![1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13]);
    }

    #[test]
    fn overflow_leaves_a_gap_of_the_dropped_size_and_joins_no_audio() {
        let mut host = FakeHost::new(
            &["mic-a"],
            Some("mic-a"),
            vec![Attempt::Stream(vec![
                now_read(tone()),
                now_read(tone_then_drop(1_000)),
                now_read(tone()),
            ])],
        );
        let events = run("mic-a", &mut host);
        // The tone fills blocks 0..512 and leaves 128 samples. The drop then ends that stretch at
        // 1280. 1000 lost frames round up to 1024, so the next block starts at 2304.
        assert_eq!(
            trace(&events),
            words(&[
                "opened",
                "block:0",
                "block:256",
                "block:512",
                "block:768",
                "block:1024",
                "block:2304",
                "block:2560",
            ])
        );
    }

    #[test]
    fn real_ring_overflow_is_counted_and_stamped_as_a_gap() {
        // A 4096-byte ring holds 2 of the 480-frame callbacks. The reader drains it every third
        // callback, so the producer overflows on each cycle.
        let frame_bytes = 4;
        let callback_frames = 480;
        let (mut producer, mut consumer) = rtrb::RingBuffer::<u8>::new(4096);
        let dropped = AtomicU64::new(0);
        let mut pipeline = Pipeline::new(16_000, 0).unwrap();
        let mut frames = FrameAssembler::default();
        let (tx, rx) = mpsc::sync_channel(4096);
        let mut skips = 0u64;
        let callbacks = 30;
        for index in 0..callbacks {
            let data: Vec<u8> = std::iter::repeat_n(0.5f32, callback_frames)
                .flat_map(|v| v.to_ne_bytes())
                .collect();
            capture_callback(&mut producer, &data, frame_bytes, &dropped);
            if index % 3 == 2 {
                let mut bytes = Vec::new();
                while let Ok(byte) = consumer.pop() {
                    bytes.push(byte);
                }
                let lost = dropped.swap(0, Ordering::AcqRel);
                let decoded = frames.push(&bytes, 4, 1, cpal::SampleFormat::F32);
                pipeline.push_mono(&decoded.mono, decoded.mono.len(), &tx);
                if lost > 0 {
                    pipeline.skip(lost).unwrap();
                    skips += 1;
                }
            }
        }
        let total_dropped = 10 * callback_frames as u64;
        let starts: Vec<u64> = rx
            .try_iter()
            .filter_map(|event| match event {
                Event::Block(block) => Some(block.start),
                _ => None,
            })
            .collect();
        assert_eq!(skips, 10);
        // Blocks never overlap, and the gaps add up to the dropped time plus at most a few
        // hundred samples per gap (the discarded partial block and the round-up).
        let gaps: u64 = starts
            .windows(2)
            .map(|pair| {
                assert!(
                    pair[1] >= pair[0] + BLOCK_SIZE as u64,
                    "overlap at {pair:?}"
                );
                pair[1] - pair[0] - BLOCK_SIZE as u64
            })
            .sum();
        assert!(
            gaps >= total_dropped,
            "gaps {gaps} < dropped {total_dropped}"
        );
        assert!(
            gaps <= total_dropped + skips * 700,
            "gaps {gaps} far above dropped {total_dropped}"
        );
    }

    #[test]
    fn frame_assembler_carries_split_stereo_samples_and_frames() {
        let mut bytes = Vec::new();
        for value in [16384i16, -16384, i16::MAX, 0] {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        let mut assembler = FrameAssembler::default();
        let mut pipeline = Pipeline::new(16_000, 0).unwrap();
        let a = assembler.push(&bytes[..1], 2, 2, cpal::SampleFormat::I16);
        let b = assembler.push(&bytes[1..3], 2, 2, cpal::SampleFormat::I16);
        assert!(a.mono.is_empty() && b.mono.is_empty());
        let c = assembler.push(&bytes[3..5], 2, 2, cpal::SampleFormat::I16);
        let d = assembler.push(&bytes[5..], 2, 2, cpal::SampleFormat::I16);
        assert_eq!(c.mono.len(), 1);
        assert!(c.mono[0].abs() < 0.0001);
        assert_eq!(d.mono.len(), 1);
        assert!((d.mono[0] - 0.5).abs() < 0.001);
        assert_eq!(pipeline.pending, Vec::<f32>::new());
        let (tx, _rx) = mpsc::sync_channel(1);
        pipeline.push_mono(&c.mono, c.mono.len(), &tx);
        pipeline.push_mono(&d.mono, d.mono.len(), &tx);
        assert_eq!(pipeline.source_frames, 2);
        assert_eq!(pipeline.pending, vec![c.mono[0], d.mono[0]]);
    }

    #[test]
    fn sinc_chunks_are_under_ten_ms_and_impulse_delay_is_bounded() {
        for rate in [16_000usize, 44_100, 48_000] {
            let (tx, rx) = mpsc::sync_channel(128);
            let mut pipeline = Pipeline::new(rate, 0).unwrap();
            assert!(pipeline.chunk <= rate / 100);
            let mut input = vec![0.0; rate];
            input[0] = 1.0;
            pipeline.push_mono(&input, input.len(), &tx);
            pipeline.finish(&tx);
            let out = rx
                .try_iter()
                .flat_map(|event| match event {
                    Event::Block(block) => block.samples.to_vec(),
                    _ => Vec::new(),
                })
                .collect::<Vec<_>>();
            let peak = out
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
                .map(|(index, _)| index)
                .unwrap();
            // The sinc filter delays an impulse by a few output samples at most.
            // The 128-tap filter delays an impulse by up to about 64 input samples.
            assert!(peak <= 24, "impulse delay at {rate}Hz was {peak} samples");
        }
    }

    #[test]
    fn resampler_keeps_speech_band_and_rejects_aliasing() {
        // 10 kHz is above the 8 kHz output Nyquist: without a steep filter it folds into 6 kHz.
        for rate in [44_100usize, 48_000] {
            let reference = 0.5 / 2f32.sqrt();
            let six = 20.0 * (tone_rms(rate, 6_000.0) / reference).log10();
            let ten = 20.0 * (tone_rms(rate, 10_000.0) / reference).log10();
            assert!(six.abs() <= 1.0, "6 kHz at {rate}Hz changed by {six:.2} dB");
            assert!(ten <= -40.0, "10 kHz at {rate}Hz only {ten:.1} dB down");
        }
    }

    /// RMS of the resampled output for a 0.5-amplitude sine, skipping the filter start-up and tail.
    fn tone_rms(rate: usize, hz: f32) -> f32 {
        let (tx, rx) = mpsc::sync_channel(4096);
        let mut pipeline = Pipeline::new(rate, 0).unwrap();
        let input: Vec<f32> = (0..rate)
            .map(|n| 0.5 * (std::f32::consts::TAU * hz * n as f32 / rate as f32).sin())
            .collect();
        pipeline.push_mono(&input, input.len(), &tx);
        pipeline.finish(&tx);
        let out: Vec<f32> = rx
            .try_iter()
            .flat_map(|event| match event {
                Event::Block(block) => block.samples.to_vec(),
                _ => Vec::new(),
            })
            .collect();
        let body = &out[2_000..out.len() - 2_000];
        (body.iter().map(|x| x * x).sum::<f32>() / body.len() as f32).sqrt()
    }

    #[test]
    fn access_denied_maps_to_denied_and_other_backend_errors_stay_lost() {
        let denied = || {
            cpal::Error::with_message(
                cpal::ErrorKind::BackendError,
                "Failed to start stream: Access is denied. (os error -2147024891)",
            )
        };
        assert_eq!(map_fault(denied()), Fault::Denied);
        assert_eq!(error_signal(&denied()), SIGNAL_DENIED);
        // A localized message with the same code still matches: the code is what we check.
        let localized = cpal::Error::with_message(
            cpal::ErrorKind::BackendError,
            "Zugriff verweigert (os error -2147024891)",
        );
        assert_eq!(map_fault(localized), Fault::Denied);
        for message in [
            "Failed to start stream: The device is not ready. (os error -2147024890)",
            "IAudioClock::GetFrequency returned zero",
            "Failed to convert device ID to string",
        ] {
            let other = || cpal::Error::with_message(cpal::ErrorKind::BackendError, message);
            assert_eq!(map_fault(other()), Fault::Lost, "{message}");
            assert_eq!(error_signal(&other()), SIGNAL_UNAVAILABLE, "{message}");
        }
    }

    #[test]
    fn reporter_sends_each_fault_once_and_waits_for_queue_capacity() {
        let (tx, rx) = mpsc::sync_channel(1);
        let mut report = Reporter::default();
        tx.send(Event::Opened).unwrap();
        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            assert!(matches!(rx.recv().unwrap(), Event::Opened));
            assert!(matches!(rx.recv().unwrap(), Event::Fault(Fault::Lost)));
            assert!(rx.recv().is_err());
        });
        assert!(report.fault(&tx, Fault::Lost));
        assert!(report.fault(&tx, Fault::Lost));
        assert_eq!(report.last_fault, Some(Fault::Lost));
        drop(tx);
        reader.join().unwrap();
    }

    #[test]
    fn block_clock_increases_across_reopened_pipelines() {
        let (tx, rx) = mpsc::sync_channel(64);
        let mut first = Pipeline::new(16_000, 0).unwrap();
        let input = vec![0.1; first.chunk * 5];
        first.push_mono(&input, input.len(), &tx);
        let events = rx.try_iter().collect::<Vec<_>>();
        assert!(!events.is_empty());
        let last_start = match events.last().unwrap() {
            Event::Block(block) => block.start,
            _ => panic!(),
        };
        let second_start = first.next_start();
        assert!(second_start > last_start);
        let mut second = Pipeline::new(16_000, second_start).unwrap();
        let input = vec![0.1; second.chunk * 5];
        second.push_mono(&input, input.len(), &tx);
        let first_after_reopen = rx.try_recv().unwrap();
        assert!(matches!(first_after_reopen, Event::Block(block) if block.start > last_start));
    }
}
