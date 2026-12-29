use atorie_voice::audio::{self, Event, Options, Source};
use hound::{SampleFormat, WavSpec, WavWriter};
use std::time::{Duration, Instant};

fn wav(bits: u16, float: bool, rate: u32, channels: u16) -> std::path::PathBuf {
    wav_frames(bits, float, rate, channels, rate as usize)
}

fn wav_frames(
    bits: u16,
    float: bool,
    rate: u32,
    channels: u16,
    frames_total: usize,
) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!(
        "atorie-audio-{}-{bits}-{float}-{rate}-{channels}-{frames_total}.wav",
        std::process::id()
    ));
    let spec = WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: bits,
        sample_format: if float {
            SampleFormat::Float
        } else {
            SampleFormat::Int
        },
    };
    let mut writer = WavWriter::create(&path, spec).unwrap();
    for frame in 0..frames_total {
        let sample = (std::f32::consts::TAU * 440.0 * frame as f32 / rate as f32).sin() * 0.6;
        for channel in 0..channels {
            let value = if channels == 2 && channel == 1 {
                sample * 0.5
            } else {
                sample
            };
            if float {
                writer.write_sample(value).unwrap();
            } else {
                let max = (1i64 << (bits - 1)) - 1;
                writer
                    .write_sample((value as f64 * max as f64) as i32)
                    .unwrap();
            }
        }
    }
    writer.finalize().unwrap();
    path
}

fn capture(path: std::path::PathBuf) -> Vec<f32> {
    let stream = audio::open(Options {
        source: Source::Wav(path.clone()),
        fast: true,
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut out = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "WAV worker did not finish");
        match stream
            .events
            .recv_timeout(Duration::from_millis(500))
            .unwrap()
        {
            Event::Opened => {}
            Event::Block(block) => out.extend(block.samples),
            Event::End => break,
            Event::Fault(fault) => panic!("generated WAV fault: {fault:?}"),
        }
    }
    std::fs::remove_file(path).unwrap();
    out
}

#[test]
fn wav_formats_rates_and_channels_resample_to_mono_16khz() {
    for rate in [16_000, 44_100, 48_000, 96_000] {
        for channels in [1, 2] {
            for (bits, float) in [(16, false), (24, false), (32, true)] {
                let samples = capture(wav(bits, float, rate, channels));
                assert_eq!(samples.len(), 63 * audio::BLOCK_SIZE);
                let body = &samples[8_000..15_000];
                let rms = (body.iter().map(|x| x * x).sum::<f32>() / body.len() as f32).sqrt();
                assert!(
                    (0.2..0.6).contains(&rms),
                    "unexpected tone rms {rms} at {rate}Hz/{channels}ch/{bits}bit"
                );
                let crossings = body
                    .windows(2)
                    .filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0)
                    .count();
                assert!(
                    (185..225).contains(&crossings),
                    "expected a 440Hz tone, observed {crossings} cycles"
                );
            }
        }
    }
}

#[test]
fn real_time_wav_releases_blocks_when_due_not_in_bursts() {
    // Block i is due at i block lengths. A busy test thread can be descheduled, so arrivals may
    // be late, but none may be clearly early. Without pacing, a 0.4 s clip finishes in a few ms
    // and fails the early check. Bursts fail the gap check: most gaps must sit near one block.
    let block = Duration::from_secs_f64(audio::BLOCK_SIZE as f64 / audio::SAMPLE_RATE as f64);
    let early_allowance = Duration::from_millis(4);
    let max_late = Duration::from_millis(200);
    let near_block = Duration::from_millis(6)..=Duration::from_millis(40);
    for rate in [16_000u32, 48_000] {
        let frames = rate as usize * 2 / 5;
        let path = wav_frames(16, false, rate, 1, frames);
        let started = Instant::now();
        let stream = audio::open(Options {
            source: Source::Wav(path.clone()),
            fast: false,
        });
        let mut arrivals = Vec::new();
        loop {
            match stream
                .events
                .recv_timeout(Duration::from_secs(5))
                .expect("WAV stalled")
            {
                Event::Opened => {}
                Event::Block(_) => arrivals.push(started.elapsed()),
                Event::End => break,
                Event::Fault(fault) => panic!("generated WAV fault: {fault:?}"),
            }
        }
        std::fs::remove_file(path).unwrap();
        let body = &arrivals[..arrivals.len() - 2];
        let last = *body.last().unwrap();
        assert!(
            last >= Duration::from_millis(350),
            "{rate}Hz 0.4 s clip: blocks ended at {last:?}, not paced"
        );
        for (index, arrival) in body.iter().enumerate() {
            let due = block * index as u32;
            assert!(
                *arrival + early_allowance >= due,
                "{rate}Hz: block {index} arrived at {arrival:?}, before its due time {due:?}"
            );
            assert!(
                *arrival <= due + max_late,
                "{rate}Hz: block {index} arrived at {arrival:?}, more than {max_late:?} after {due:?}"
            );
        }
        let gaps: Vec<Duration> = body.windows(2).map(|pair| pair[1] - pair[0]).collect();
        let near = gaps.iter().filter(|gap| near_block.contains(gap)).count();
        assert!(
            near * 4 >= gaps.len() * 3,
            "{rate}Hz: only {near} of {} gaps are near one block; blocks arrived in bursts",
            gaps.len()
        );
    }
}
