//! T2 owns this directory. No audio API may be used outside this crate.
use crate::wire::{Fault, Mic};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use {cpal as _, hound as _, rtrb as _, rubato as _};

pub const SAMPLE_RATE: u64 = 16000;
pub const BLOCK_SIZE: usize = 256;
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
}
/// List at most 32 input devices without opening a stream. Identifiers must be stable.
/// T1 stub: no devices. T2 supplies device enumeration.
pub fn list_mics() -> Result<Vec<Mic>, Fault> {
    Ok(Vec::new())
}
/// Start a source and return immediately. T1 stub reports no_mic for capture and lost
/// for WAV, rather than pretending to capture. T2 replaces this body and Stream internals.
pub fn open(options: Options) -> Stream {
    let (tx, events) = mpsc::channel();
    let fault = match options.source {
        Source::Mic(_) => Fault::NoMic,
        Source::Wav(_) => Fault::Lost,
    };
    let _ = tx.send(Event::Fault(fault));
    Stream { events }
}
