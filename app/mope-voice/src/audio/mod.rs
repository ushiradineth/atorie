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
    let mut last_fault = None;
    while !stop.load(Ordering::Acquire) {
        let host = cpal::default_host();
        let default_id = host
            .default_input_device()
            .and_then(|device| device.id().ok())
            .map(|device_id| device_id.to_string());
        let available = host
            .input_devices()
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|device| device.id().ok())
            .map(|device_id| device_id.to_string())
            .collect::<Vec<_>>();
        let selected = resolve_id(&id, default_id.as_deref(), &available);
        let device = match selected {
            Ok(device_id) => device_id
                .parse::<cpal::DeviceId>()
                .ok()
                .and_then(|device_id| host.device_by_id(&device_id)),
            Err(fault) => {
                publish_fault(tx, &mut last_fault, fault);
                sleep_retry(stop);
                continue;
            }
        };
        let Some(device) = device else {
            publish_fault(tx, &mut last_fault, Fault::Lost);
            sleep_retry(stop);
            continue;
        };
        let config = match device.default_input_config() {
            Ok(config) => config,
            Err(error) => {
                publish_fault(tx, &mut last_fault, map_fault(error));
                sleep_retry(stop);
                continue;
            }
        };
        let (producer, mut consumer) = rtrb::RingBuffer::<u64>::new(RING_SAMPLES);
        let signal = Arc::new(AtomicU8::new(0));
        let build = build_capture(&device, config, producer, Arc::clone(&signal));
        let stream = match build {
            Ok(stream) => stream,
            Err(error) => {
                publish_fault(tx, &mut last_fault, map_fault(error));
                sleep_retry(stop);
                continue;
            }
        };
        if let Err(error) = stream.play() {
            publish_fault(tx, &mut last_fault, map_fault(error));
            sleep_retry(stop);
            continue;
        }
        if tx.send(Event::Opened).is_err() {
            return;
        }
        last_fault = None;
        let rate = config.sample_rate() as usize;
        let channels = config.channels() as usize;
        let format = config.sample_format();
        let mut pipeline = match Pipeline::new(rate, channels) {
            Ok(pipeline) => pipeline,
            Err(_) => {
                publish_fault(tx, &mut last_fault, Fault::Lost);
                sleep_retry(stop);
                continue;
            }
        };
        let mut silent_since = Instant::now();
        let mut is_silent = false;
        loop {
            if stop.load(Ordering::Acquire) {
                return;
            }
            match signal.swap(0, Ordering::AcqRel) {
                1 => break,
                2 => {
                    publish_fault(tx, &mut last_fault, Fault::Lost);
                    break;
                }
                _ => {}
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
                        publish_fault(tx, &mut last_fault, Fault::None);
                        last_fault = None;
                        is_silent = false;
                    }
                }
                pipeline.push_raw(&samples, channels, format, samples.len() / channels, tx);
            }
            if !is_silent && silent_since.elapsed() >= Duration::from_secs(3) {
                publish_fault(tx, &mut last_fault, Fault::Silent);
                is_silent = true;
            }
            thread::sleep(Duration::from_millis(4));
        }
        drop(stream);
        if stop.load(Ordering::Acquire) {
            return;
        }
        // A default device invalidation is expected on endpoint changes. Re-query it;
        // a specifically selected id is looked up again and is never replaced.
        sleep_retry(stop);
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
        let code = if error.kind() == cpal::ErrorKind::StreamInvalidated {
            1
        } else {
            2
        };
        signal.store(code, Ordering::Release);
    };
    macro_rules! build {
        ($ty:ty) => {{
            device.build_input_stream::<$ty, _, _>(
                stream_config.clone(),
                move |data, _| {
                    for sample in data {
                        if producer.push((*sample) as u64).is_err() {
                            callback_signal.store(2, Ordering::Release);
                            break;
                        }
                    }
                },
                on_error,
                Some(Duration::from_secs(1)),
            )
        }};
    }
    macro_rules! build_float {
        ($ty:ty) => {{
            device.build_input_stream::<$ty, _, _>(
                stream_config.clone(),
                move |data, _| {
                    for sample in data {
                        if producer.push(sample.to_bits() as u64).is_err() {
                            callback_signal.store(2, Ordering::Release);
                            break;
                        }
                    }
                },
                on_error,
                Some(Duration::from_secs(1)),
            )
        }};
    }
    match config.sample_format() {
        cpal::SampleFormat::I8 => build!(i8),
        cpal::SampleFormat::I16 => build!(i16),
        cpal::SampleFormat::I24 => build!(i32),
        cpal::SampleFormat::I32 => build!(i32),
        cpal::SampleFormat::I64 => build!(i64),
        cpal::SampleFormat::U8 => build!(u8),
        cpal::SampleFormat::U16 => build!(u16),
        cpal::SampleFormat::U24 => build!(u32),
        cpal::SampleFormat::U32 => build!(u32),
        cpal::SampleFormat::U64 => build!(u64),
        cpal::SampleFormat::F32 => build_float!(f32),
        cpal::SampleFormat::F64 => build_float!(f64),
        cpal::SampleFormat::DsdU8 => build!(u8),
        cpal::SampleFormat::DsdU16 => build!(u16),
        cpal::SampleFormat::DsdU32 => build!(u32),
        _ => Err(cpal::Error::new(cpal::ErrorKind::UnsupportedConfig)),
    }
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
    let mut pipeline = match Pipeline::new(spec.sample_rate as usize, spec.channels as usize) {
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
    input_rate: usize,
    source_frames: u64,
    out_samples: Vec<f32>,
    block_start: u64,
    pending: Vec<f32>,
}
impl Pipeline {
    fn new(
        input_rate: usize,
        _channels: usize,
    ) -> Result<Self, rubato::ResamplerConstructionError> {
        Ok(Self {
            resampler: Fft::<f32>::new(
                input_rate,
                SAMPLE_RATE as usize,
                1024,
                1,
                FixedSync::Input,
            )?,
            input: vec![vec![0.; 1024]],
            input_rate,
            source_frames: 0,
            out_samples: Vec::with_capacity(2048),
            block_start: 0,
            pending: Vec::with_capacity(2048),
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
        while self.pending.len() >= 1024 {
            self.input[0].copy_from_slice(&self.pending[..1024]);
            self.pending.drain(..1024);
            let Ok(output) = self.resampler.process(
                &rubato::audioadapter_buffers::direct::SequentialSliceOfVecs::new(
                    &self.input,
                    1,
                    1024,
                )
                .unwrap(),
                None,
            ) else {
                return;
            };
            let target = ((self.source_frames as u128 * SAMPLE_RATE as u128)
                / self.input_rate as u128) as usize;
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
        let target =
            ((self.source_frames as u128 * SAMPLE_RATE as u128) / self.input_rate as u128) as usize;
        let end = target.div_ceil(BLOCK_SIZE) * BLOCK_SIZE;
        self.out_samples
            .resize(end.saturating_sub(self.block_start as usize), 0.0);
        self.emit_blocks(tx);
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

fn resolve_id(
    requested: &str,
    default: Option<&str>,
    available: &[String],
) -> Result<String, Fault> {
    if requested == "default" {
        return default.map(str::to_owned).ok_or(Fault::NoMic);
    }
    if available.iter().any(|id| id == requested) {
        Ok(requested.to_owned())
    } else {
        Err(Fault::Lost)
    }
}
fn publish_fault(tx: &SyncSender<Event>, previous: &mut Option<Fault>, fault: Fault) {
    if *previous != Some(fault) {
        let _ = tx.try_send(Event::Fault(fault));
        *previous = Some(fault);
    }
}
fn sleep_retry(stop: &AtomicBool) {
    for _ in 0..20 {
        if stop.load(Ordering::Acquire) {
            return;
        }
        thread::sleep(RETRY / 20);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_pcm_samples() {
        assert_eq!(decode_sample(0x8000, cpal::SampleFormat::I16), -1.0);
        assert_eq!(decode_sample(0x7fffff, cpal::SampleFormat::I24), 0.9999999);
    }

    #[test]
    fn fake_device_retries_faults_recovers_and_tracks_default_only_when_requested() {
        let first = "wasapi:mic-a".to_owned();
        let second = "wasapi:mic-b".to_owned();
        assert_eq!(
            resolve_id("selected", None, std::slice::from_ref(&first)),
            Err(Fault::Lost)
        );
        assert_eq!(fault_for_kind(cpal::ErrorKind::DeviceBusy), Fault::Busy);
        assert_eq!(
            fault_for_kind(cpal::ErrorKind::DeviceNotAvailable),
            Fault::Lost
        );
        assert_eq!(
            resolve_id(&first, None, std::slice::from_ref(&first)),
            Ok(first.clone())
        );

        let mut default = Some(first.as_str());
        assert_eq!(
            resolve_id("default", default, &[first.clone(), second.clone()]),
            Ok(first.clone())
        );
        default = Some(second.as_str());
        assert_eq!(
            resolve_id("default", default, &[first.clone(), second.clone()]),
            Ok(second.clone())
        );
        assert_eq!(
            resolve_id(&first, default, std::slice::from_ref(&first)),
            Ok(first.clone())
        );
        assert_eq!(resolve_id(&first, default, &[]), Err(Fault::Lost));
    }
}
