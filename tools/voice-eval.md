# Local emotion evaluation

Run inside `nix develop`:

```sh
./tools/voice-eval.sh --model /local/sensevoice-small.int8.onnx
./tools/voice-eval.sh --model /local/sensevoice-small.int8.onnx --assets /local/assets --full
```

The default check adds only short synthetic and rules tests and one engine test on a committed CMU ARCTIC clip (about 10 seconds in debug). Tests that need the external model are ignored in the regular check and print `SKIP` if run without `MOPE_SENSEVOICE_MODEL`. The script verifies the model's SHA-256 and enables the real-model tests when its path is supplied. It never downloads, records or writes audio, features, transcripts or model output. Only aggregate numbers are printed.

Local corpus layout (not shipped): `emo/meta.json` and 16 kHz mono 16-bit `emo/<id>.wav`, `esc/{laughing,keyboard_typing,mouse_click,breathing,coughing}-<0..29>.wav`, `arctic/<speaker>-<id>.wav`. The metadata reader selects only id, speaker and emotion label and discards all other fields. CREMA-D label strings are ANG/HAP/NEU/SAD, MELD integer labels are 0/3/4/5/6 for anger/joy/neutral/sadness/surprise. Fear and disgust are excluded, and speakers need at least fifteen labelled clips. No samples or identity labels are printed or saved.

## What the full run measures

- `corpus`: CREMA-D and MELD, first three seconds of each clip, ten deterministic clip orders, causal per-speaker baselines, and the section 5 decision (`choose`) before streaming guards. Speakers are split by a fixed hash: the **tune** half chose the absolute floors and sd floors, and the **report** half is the one quoted. The test asserts the section 8 clip targets on the report half.
- `neutral_reading_and_cpu_paced`: three minutes of each of four report ARCTIC speakers' neutral sentences (looped), in real time, through `Emotion::process` at the live run cost, with a -50 dBFS RMS speech proxy in place of the T3 gate. Basic and model mode run one after the other, and nothing else runs meanwhile, because the test measures this process's CPU and lag. It asserts that the mean mood changes a minute over the four speakers is at most 2.0, that no speaker is above 2.67 (a hard 2.0 per speaker measures jitter: three minutes resolves .33 a minute), worst analysis lag under 1 s, and CPU share per emotion instance at most 20%. The gate can fail on run-to-run jitter near 2.0; see voice.md section 8.
- `silence_returns_to_neutral`: after real speech, silence must return the mood to neutral within 12 s, in both modes.
- `laughter_stream`: every five-second ESC clip through the streaming path at normal cost. Asserts laughing recall at least 70%, keyboard and mouse at most 2%, and breathing at most 6%.
- `live_pace_with_a_slow_model_drops_nothing_and_keeps_the_budget` (committed, runs in the default check): about six seconds of audio in real time through a bounded queue, with a classifier that sleeps 250 ms per answer. It asserts no dropped blocks, no gaps, worst lag under 1 s and the 20% budget.

`grid_experiment` (run with `tools/voice-eval.sh --model FILE --assets DIR --grid`) replays the same production `Emotion::process` path for each parameter set, with the real model, at a simulated run cost of 200 ms and of 500 ms. The simulated clock makes the cadence the same on every machine, and the model load time is not counted. It prints the per-speaker mood changes per minute on the tune and report speakers, and the clip scores for each set.

## Scope

These scores are not live streaming accuracy. Clip-level scores are one decision per clip, as the plan's table is. The laughter stream uses the RMS proxy, not the T3 gate. The reading is three minutes of one speaker's sentences per report speaker, looped, not ten minutes of new human speech. The reporting speakers were visible while the floors were chosen, so the report numbers are optimistic. Windows CPU cost, anti-cheat and real speech on Windows remain for a person to check.

## External model and terms, checked 2026-12-28

- SenseVoiceSmall by FunAudioLLM / FunASR, Alibaba Group. [Original weights](https://huggingface.co/FunAudioLLM/SenseVoiceSmall), [FunASR Model License v1.1 and commercial-use clarification](https://github.com/QwenAudio/SenseVoice/blob/main/MODEL_LICENSE.md). The clarification permits commercial use and converted/quantized derivatives, with source/author credit and the SenseVoiceSmall name retained.
- Third-party conversion: [csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17](https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17), repository revision `2365baeacb507f821a0c8120fcee3d484dba7a07`. Its card contains only an upstream source link and states no separate licence of its own. The supplied repository API snapshot has no licence tag. That does not establish redistribution terms for this converter's contributions. **Do not redistribute this file. The user downloads it separately from that source.** This task includes no voice pack, weights, token table or converter code.
- File: `model.int8.onnx` (named `sensevoice-small.int8.onnx` locally), SHA-256 `c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51`, verified against the supplied source copy. Direct sandbox downloads from that Hugging Face URL returned HTTP 404; the manager supplied a read-only local copy and licence/card snapshots instead.
- The frontend is an original Rust implementation of the specified Kaldi recipe, tested against `kaldi_native_fbank` on deterministic synthetic data. The small saved reference contains derived synthetic features, no recording. The model reference contains only five synthetic emotion log-probabilities and one laughter probability from ONNX Runtime. Runtime metadata supplies 560 mean/scale values; they are not copied from a token table.
- CMU ARCTIC permits use with attribution; ESC-50 is CC BY-NC, CREMA-D is ODbL, MELD is GPL-3.0 per the plan. These evaluation sources remain local and uncommitted. They are not redistributed with these tests.

## Runtime limits

The existing engine owns the emotion worker. This module lowers that worker and RTen's private one-thread pool below normal priority: utility QoS on macOS, THREAD_PRIORITY_BELOW_NORMAL on Windows. A macOS test reads back QoS and verifies that the parent thread is unchanged. Live analysis never sleeps. Each run's wall time is measured, and the next run starts no sooner than 5 times that cost after the previous start, and never sooner than 1 s. Only the newest 3 s are analysed. Skipped windows cost nothing, and blocks keep flowing, so a slow PC updates moods less often but never backs up the audio or the mouth. Model load time is charged to the schedule once, without stalling the stream. Fast WAV replay (`--fast`) and the evaluations use a simulated run cost of 200 ms, or 500 ms where stated, so their cadence does not depend on the machine. There is no inference on windows with less than 1.2 s of confirmed speech, including during initialization. Initialization checks the file type, exact size, SHA-256 and metadata; it runs no synthetic warmup inference. Calibration uses the same budget and model seam and leaves the active baseline unchanged until the engine installs a validated profile.

The public T1 contract supplies confirmed speech, not the provisional/held mouth gate, so silence uses the last confirmed-speech block. This can start silence decay up to the gate's hold interval earlier. A source-offset gap drops window audio, smoothing, consecutive guards and active mood/laugh, while preserving the speaker baseline. The engine separately discards stale-generation results on source faults. Missing/unusable supplied models return basic mode and `model_bad` at initialization. Basic mode is neutral/hype only, following SPEC and the manager's correction to the original task.
