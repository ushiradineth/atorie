use atorie_voice::{
    audio, emotion,
    engine::Engine,
    mouth::Mouth,
    wire::{Command, Message, Mode, PROFILE_LIMIT, Writer},
};
use std::{
    ffi::OsString,
    io::{self, BufRead},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::Duration,
};

#[derive(Debug)]
struct Arguments {
    list: bool,
    source: audio::Source,
    model: Option<PathBuf>,
    fast: bool,
}
impl Arguments {
    fn parse(args: impl Iterator<Item = OsString>) -> Result<Self, ()> {
        let mut args = args;
        let mut list = false;
        let mut mic = None;
        let mut wav = None;
        let mut model = None;
        let mut fast = false;
        while let Some(arg) = args.next() {
            match arg.to_str().ok_or(())? {
                "--list" if !list => list = true,
                "--mic" if mic.is_none() => {
                    mic = Some(
                        args.next()
                            .filter(|x| !x.is_empty() && !x.to_string_lossy().starts_with("--"))
                            .ok_or(())?
                            .into_string()
                            .map_err(|_| ())?,
                    );
                }
                "--wav" if wav.is_none() => {
                    wav = Some(PathBuf::from(
                        args.next()
                            .filter(|x| !x.is_empty() && !x.to_string_lossy().starts_with("--"))
                            .ok_or(())?,
                    ));
                }
                "--model" if model.is_none() => {
                    model = Some(PathBuf::from(
                        args.next()
                            .filter(|x| !x.is_empty() && !x.to_string_lossy().starts_with("--"))
                            .ok_or(())?,
                    ));
                }
                "--fast" if !fast => fast = true,
                _ => return Err(()),
            }
        }
        if (mic.is_some() && wav.is_some())
            || (fast && wav.is_none())
            || (list && (mic.is_some() || wav.is_some() || model.is_some() || fast))
        {
            return Err(());
        }
        Ok(Self {
            list,
            source: wav
                .map(audio::Source::Wav)
                .unwrap_or_else(|| audio::Source::Mic(mic.unwrap_or_else(|| "default".into()))),
            model,
            fast,
        })
    }
}
/// Read bounded lines without ever retaining/printing malformed or oversize input.
/// EOF terminates the entire child directly, even if stdout is backpressured, device
/// open is blocked or a model is still loading. No worker joins may hold shutdown up.
fn read_commands(tx: mpsc::Sender<Command>) {
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut line = Vec::new();
    let mut discard = false;
    loop {
        let available = match input.fill_buf() {
            Ok(b) if !b.is_empty() => b,
            _ => {
                // SAFETY: stdin EOF ends this disposable child. Bypass Rust stdout cleanup,
                // which can wait forever behind a blocked writer or its held lock.
                unsafe { libc::_exit(0) }
            }
        };
        let count = available
            .iter()
            .position(|x| *x == b'\n')
            .map_or(available.len(), |i| i + 1);
        let ended = available[count - 1] == b'\n';
        if !discard {
            if line.len() + count > PROFILE_LIMIT + 1 {
                line.clear();
                discard = true;
            } else {
                line.extend_from_slice(&available[..count]);
            }
        }
        input.consume(count);
        if ended {
            if !discard
                && let Ok(text) = std::str::from_utf8(&line)
                && let Ok(command) = Command::parse(text.trim_end_matches(['\r', '\n']))
            {
                // Never block stdin behind DSP work: EOF must always be observable.
                if tx.send(command).is_err() {
                    return;
                }
            }
            line.clear();
            discard = false;
        }
    }
}
fn run(args: Arguments) -> io::Result<()> {
    if args.list {
        let list = audio::list_mics().unwrap_or_default();
        Writer::new(io::stdout().lock(), Mode::Basic).send(0, Message::Mics { list })?;
        return Ok(());
    }
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || read_commands(tx));
    let mut engine = Engine::new(
        Mouth::default(),
        io::stdout().lock(),
        move || emotion::Emotion::for_run(args.model.as_deref(), args.fast),
        args.fast,
    );
    while !engine.initialized() {
        for command in rx.try_iter().take(32) {
            engine.command(command)?;
        }
        engine.poll()?;
        thread::sleep(Duration::from_millis(1));
    }
    let stream = audio::open(audio::Options {
        source: args.source,
        fast: args.fast,
    });
    loop {
        for _ in 0..32 {
            match rx.try_recv() {
                Ok(command) => engine.command(command)?,
                Err(_) => break,
            }
        }
        match stream.events.recv_timeout(Duration::from_millis(1)) {
            Ok(event) => engine.event(event)?,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => thread::sleep(Duration::from_millis(1)),
        }
        engine.poll()?;
    }
}
fn main() {
    let args = match Arguments::parse(std::env::args_os().skip(1)) {
        Ok(a) => a,
        Err(()) => {
            eprintln!(
                "usage: atorie-voice --list | [--mic ID | --wav FILE [--fast]] [--model FILE]"
            );
            std::process::exit(2)
        }
    };
    if run(args).is_err() {
        std::process::exit(1)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arguments() {
        for args in [
            vec!["--list"],
            vec!["--mic", "default"],
            vec!["--wav", "clip.wav", "--fast", "--model", "pack.onnx"],
            vec![],
        ] {
            assert!(Arguments::parse(args.into_iter().map(OsString::from)).is_ok());
        }
        for args in [
            vec!["--fast"],
            vec!["--mic"],
            vec!["--wav", "--fast"],
            vec!["--list", "--mic", "default"],
            vec!["--mic", "x", "--wav", "x"],
            vec!["--other"],
            vec!["--fast", "--fast"],
        ] {
            assert!(Arguments::parse(args.into_iter().map(OsString::from)).is_err());
        }
    }
}
