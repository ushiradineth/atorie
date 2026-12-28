//! Strict, versioned JSON-lines boundary. Audio and model text have no wire representation.
use serde::{Deserialize, Serialize};
use std::io::{self, Write};

pub const LINE_LIMIT: usize = 256;
pub const PROFILE_LIMIT: usize = 4096;
pub const MICS_LIMIT: usize = 16384;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mood {
    Neutral,
    Happy,
    Hype,
    Angry,
    Sad,
    Surprised,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Allowed {
    Happy,
    Hype,
    Angry,
    Sad,
    Surprised,
    Laugh,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Basic,
    Model,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    None,
    NoMic,
    Lost,
    Busy,
    Denied,
    Silent,
    ModelBad,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Quiet,
    Talk,
    Aa,
    Ih,
    Ou,
    Ee,
    Oh,
    Done,
    Failed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Start,
    Cancel,
}

/// Full tune, using Config's voiceGate/Mouth/Mood/Sense/Hold/Allow values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tune {
    pub gate: f32,
    pub mouth: f32,
    pub mood: u8,
    pub sense: f32,
    pub hold: f32,
    pub allow: Vec<Allowed>,
}
impl Default for Tune {
    fn default() -> Self {
        Self {
            gate: -50.,
            mouth: 1.,
            mood: 1,
            sense: 1.,
            hold: 4.,
            allow: vec![
                Allowed::Happy,
                Allowed::Hype,
                Allowed::Angry,
                Allowed::Sad,
                Allowed::Surprised,
                Allowed::Laugh,
            ],
        }
    }
}
impl Tune {
    pub fn valid(&self) -> bool {
        range(self.gate, -70., -20.)
            && range(self.mouth, 0.3, 2.)
            && self.mood <= 1
            && range(self.sense, 0.5, 2.)
            && range(self.hold, 1., 20.)
            && self.allow.len() <= 6
            && self
                .allow
                .iter()
                .enumerate()
                .all(|(i, x)| !self.allow[..i].contains(x))
    }
}

/// Numeric-only schema; feature order is loud, pitch, high, H, S, A, N, U.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub version: u8,
    pub mouth: crate::mouth::ProfilePart,
    pub emotion: crate::emotion::ProfilePart,
}
impl Profile {
    /// Quantise the saved representation before validation/installation, so serialising
    /// it obeys the protocol and a saved profile loads without another conversion.
    pub fn round_wire(&mut self) {
        let round = |x: &mut f32| *x = (*x * 100.).round() / 100.;
        for x in [
            &mut self.mouth.noise,
            &mut self.mouth.lo,
            &mut self.mouth.hi,
        ] {
            round(x);
        }
        for x in self
            .mouth
            .vowels
            .iter_mut()
            .flatten()
            .chain(self.mouth.sd.iter_mut())
            .chain(self.emotion.mean.iter_mut())
            .chain(self.emotion.sd.iter_mut())
        {
            round(x);
        }
    }
    pub fn valid(&self) -> bool {
        self.version == 1 && self.mouth.valid() && self.emotion.valid()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Tune {
        #[serde(flatten)]
        values: Tune,
    },
    Profile {
        data: Box<Profile>,
    },
    Calibrate {
        op: Operation,
    },
}
impl Command {
    /// Reject unknown keys, invalid numbers and oversize input before it reaches a module.
    pub fn parse(line: &str) -> Result<Self, &'static str> {
        if line.len() > PROFILE_LIMIT {
            return Err("line_size");
        }
        let value: Self = serde_json::from_str(line).map_err(|_| "command")?;
        let valid = match &value {
            Self::Tune { values } => line.len() < LINE_LIMIT && values.valid(),
            Self::Profile { data } => data.valid(),
            Self::Calibrate { .. } => line.len() < LINE_LIMIT,
        };
        if valid { Ok(value) } else { Err("range") }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mic {
    pub id: String,
    pub name: String,
    pub default: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
pub enum Message {
    Ready {
        emotion: Mode,
    },
    Mouth {
        open: f32,
        v: [f32; 5],
    },
    Mood {
        mood: Mood,
        level: f32,
        arousal: f32,
        valence: f32,
    },
    Laugh {
        on: bool,
    },
    Meter {
        db: f32,
        noise: f32,
        speech: bool,
    },
    Calib {
        step: Step,
        left: f32,
        ok: bool,
    },
    Profile {
        data: Box<Profile>,
    },
    Fault {
        code: Fault,
    },
    Mics {
        list: Vec<Mic>,
    },
}
impl Message {
    pub fn valid(&self) -> bool {
        match self {
            Self::Mouth { open, v } => {
                range(*open, 0., 1.)
                    && v.iter().all(|x| range(*x, 0., 1.))
                    && (v.iter().sum::<f32>() - 1.).abs() <= 0.011
            }
            Self::Mood {
                level,
                arousal,
                valence,
                ..
            } => range(*level, 0., 1.) && range(*arousal, -1., 1.) && range(*valence, -1., 1.),
            Self::Meter { db, noise, .. } => range(*db, -90., 0.) && range(*noise, -90., 0.),
            Self::Calib { left, step, .. } => {
                range(*left, 0., 10.) && (!matches!(step, Step::Done | Step::Failed) || *left == 0.)
            }
            Self::Profile { data } => data.valid(),
            Self::Mics { list } => list.len() <= 32 && list.iter().all(|m| !m.id.is_empty()),
            _ => true,
        }
    }
    /// This is also the server's receive boundary. Mode rules are checked separately by Writer.
    pub fn parse(line: &str) -> Result<Self, &'static str> {
        if line.len() > MICS_LIMIT {
            return Err("line_size");
        }
        let message: Self = serde_json::from_str(line).map_err(|_| "message")?;
        if message.valid()
            && line.len() <= message.limit()
            && (message.limit() != LINE_LIMIT || line.len() < LINE_LIMIT)
        {
            Ok(message)
        } else {
            Err("range")
        }
    }
    fn limit(&self) -> usize {
        match self {
            Self::Profile { .. } => PROFILE_LIMIT,
            Self::Mics { .. } => MICS_LIMIT,
            _ => LINE_LIMIT,
        }
    }
    fn slot(&self) -> usize {
        match self {
            Self::Ready { .. } => 0,
            Self::Mouth { .. } => 1,
            Self::Mood { .. } => 2,
            Self::Laugh { .. } => 3,
            Self::Meter { .. } => 4,
            Self::Calib { .. } => 5,
            Self::Profile { .. } => 6,
            Self::Fault { .. } => 7,
            Self::Mics { .. } => 8,
        }
    }
    fn period(&self) -> u64 {
        match self {
            Self::Mouth { .. } => 512,
            Self::Meter { .. } => 1600,
            Self::Calib { .. } => 3200,
            _ => 0,
        }
    }
}
pub fn range(x: f32, lo: f32, hi: f32) -> bool {
    x.is_finite() && x >= lo && x <= hi
}

/// One owner of stdout. `at` is the count of 16 kHz samples consumed, never a wall clock.
/// Rounds before comparing; mouth edges bypass the 32 ms cap. Call on each block so
/// a suppressed change can be delivered later. Non-neutral mood has a 1 s heartbeat.
pub struct Writer<W> {
    sink: W,
    last: [Option<(u64, Message)>; 9],
    mode: Mode,
}
impl<W: Write> Writer<W> {
    pub fn new(sink: W, mode: Mode) -> Self {
        Self {
            sink,
            last: std::array::from_fn(|_| None),
            mode,
        }
    }
    /// Backend initialization establishes validation mode before a stream can open.
    /// This changes no output; Ready remains tied to an actual stream opening.
    pub(crate) fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }
    pub fn send(&mut self, at: u64, mut m: Message) -> io::Result<bool> {
        if !m.valid() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "wire_range"));
        }
        if self.mode == Mode::Basic
            && (matches!(m, Message::Laugh { .. })
                || matches!(m, Message::Mood { mood, valence, .. } if !matches!(mood,Mood::Neutral|Mood::Hype) || valence != 0.))
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "basic_mode"));
        }
        // Round only the transmitted copy; calibration stores the same quantised profile.
        let round = |x: &mut f32| *x = (*x * 100.).round() / 100.;
        match &mut m {
            Message::Mouth { open, v } => {
                round(open);
                // Largest remainder makes the five rounded weights sum exactly to one.
                let mut cents = v.map(|x| (x * 100.).floor() as i32);
                let mut order = [0, 1, 2, 3, 4];
                order.sort_by(|a, b| {
                    (v[*b] * 100. - cents[*b] as f32).total_cmp(&(v[*a] * 100. - cents[*a] as f32))
                });
                let missing = 100 - cents.iter().sum::<i32>();
                if !(0..=5).contains(&missing) {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "weights"));
                }
                for i in order.into_iter().take(missing as usize) {
                    cents[i] += 1;
                }
                *v = cents.map(|x| x as f32 / 100.);
            }
            Message::Mood {
                level,
                arousal,
                valence,
                ..
            } => {
                round(level);
                round(arousal);
                round(valence);
            }
            Message::Meter { db, noise, .. } => {
                round(db);
                round(noise);
            }
            Message::Calib { left, .. } => round(left),
            Message::Profile { data } => data.round_wire(),
            _ => {}
        }
        if !m.valid() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "rounded_range"));
        }
        let slot = m.slot();
        if let Some((then, prev)) = &self.last[slot] {
            let elapsed = at.saturating_sub(*then);
            let edge = matches!((&m,prev),(Message::Mouth {open:a,..},Message::Mouth {open:b,..}) if (*a==0.) != (*b==0.));
            let calib_edge =
                matches!((&m,prev),(Message::Calib {step:a,..},Message::Calib {step:b,..}) if a!=b);
            let heartbeat =
                matches!(m,Message::Mood {mood,..} if mood!=Mood::Neutral) && elapsed >= 16000;
            let periodic = matches!(
                m,
                Message::Meter { .. }
                    | Message::Calib { .. }
                    | Message::Ready { .. }
                    | Message::Profile { .. }
            );
            if !edge
                && !calib_edge
                && (elapsed < m.period() || (m == *prev && !heartbeat && !periodic))
            {
                return Ok(false);
            }
        }
        let line = serde_json::to_vec(&m)?;
        if line.len() > m.limit() || (m.limit() == LINE_LIMIT && line.len() == LINE_LIMIT) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "wire_size"));
        }
        self.sink.write_all(&line)?;
        self.sink.write_all(b"\n")?;
        self.sink.flush()?;
        if let Message::Ready { emotion } = m {
            self.set_mode(emotion);
        }
        // Advance periodic deadlines, rather than restarting from the late block's
        // timestamp. Skip missed ticks instead of sending a catch-up burst.
        let scheduled = if matches!(m, Message::Meter { .. } | Message::Calib { .. })
            && let Some((then, _)) = &self.last[slot]
        {
            then + at.saturating_sub(*then) / m.period() * m.period()
        } else {
            at
        };
        self.last[slot] = Some((scheduled, m));
        Ok(true)
    }
    pub fn into_inner(self) -> W {
        self.sink
    }
}
