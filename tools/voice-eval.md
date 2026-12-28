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
- `neutral_reading_silence_and_cpu`: about three minutes of each of four report ARCTIC speakers' neutral sentences (looped), through the production stream with a -50 dBFS RMS speech proxy in place of the T3 gate. Runs in basic and model mode, each speaker on its own thread with real throttling. It asserts at most two mood changes a minute per speaker, CPU share per emotion instance at most 20%, and that a hype mood returns to neutral within 12 s of silence.
- `slow_inference_cpu`: forced over-budget inference, checking that debt throttles the worker.
- `laughter_stream`: every five-second ESC clip through the production windows. Asserts laughing recall at least 70%, keyboard and mouse at most 2%, and breathing at most 6%.

`grid_experiment` (run by hand with `--ignored --nocapture`, not by the script) records every clip and speaker once, then replays the production stream under alternative parameter sets. It prints the trade-off table in section 5 and the distributions used to choose the floors. Its `shipped` row replays the production `Emotion::process` with recorded classifier answers, so it measures the production decisions.

## Scope

These scores are not live streaming accuracy. Clip-level scores are one decision per clip, as the plan's table is. The laughter stream uses the RMS proxy, not the T3 gate. The reading is three minutes of one speaker's sentences per report speaker, looped, not ten minutes of new human speech. The reporting speakers were visible while the floors were chosen, so the report numbers are optimistic. Windows CPU cost, anti-cheat and real speech on Windows remain for a person to check.

## External model and terms, checked 2026-12-28

- SenseVoiceSmall by FunAudioLLM / FunASR, Alibaba Group. [Original weights](https://huggingface.co/FunAudioLLM/SenseVoiceSmall), [FunASR Model License v1.1 and commercial-use clarification](https://github.com/QwenAudio/SenseVoice/blob/main/MODEL_LICENSE.md). The clarification permits commercial use and converted/quantized derivatives, with source/author credit and the SenseVoiceSmall name retained.
- Third-party conversion: [csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17](https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17), repository revision `2365baeacb507f821a0c8120fcee3d484dba7a07`. Its card contains only an upstream source link and states no separate licence of its own. The supplied repository API snapshot has no licence tag. That does not establish redistribution terms for this converter's contributions. **Do not redistribute this file. The user downloads it separately from that source.** This task includes no voice pack, weights, token table or converter code.
- File: `model.int8.onnx` (named `sensevoice-small.int8.onnx` locally), SHA-256 `c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51`, verified against the supplied source copy. Direct sandbox downloads from that Hugging Face URL returned HTTP 404; the manager supplied a read-only local copy and licence/card snapshots instead.
- The frontend is an original Rust implementation of the specified Kaldi recipe, tested against `kaldi_native_fbank` on deterministic synthetic data. The small saved reference contains derived synthetic features, no recording. The model reference contains only five synthetic emotion log-probabilities and one laughter probability from ONNX Runtime. Runtime metadata supplies 560 mean/scale values; they are not copied from a token table.
- CMU ARCTIC permits use with attribution; ESC-50 is CC BY-NC, CREMA-D is ODbL, MELD is GPL-3.0 per the plan. These evaluation sources remain local and uncommitted. They are not redistributed with these tests.

## Runtime limits

The existing engine owns the emotion worker. This module lowers that worker and RTen's private one-thread pool below normal priority: utility QoS on macOS, THREAD_PRIORITY_BELOW_NORMAL on Windows. A macOS test reads back QoS and verifies that the parent thread is unchanged. The whole window's analysis cost is charged conservatively using wall time; before further analysis, four times that cost must have elapsed idle. Thus a slow run reduces throughput, and fast replay retains its sample order and deterministic decisions while taking longer in wall time. There is no inference on windows with less than 1.2 s of confirmed speech, including during initialization. Initialization checks the file type, exact size, SHA-256 and metadata; it runs no synthetic warmup inference. Calibration uses the same budget and model seam and leaves the active baseline unchanged until the engine installs a validated profile.

The public T1 contract supplies confirmed speech, not the provisional/held mouth gate, so silence uses the last confirmed-speech block. This can start silence decay up to the gate's hold interval earlier. A source-offset gap drops window audio, smoothing, consecutive guards and active mood/laugh, while preserving the speaker baseline. The engine separately discards stale-generation results on source faults. Missing/unusable supplied models return basic mode and `model_bad` at initialization. Basic mode is neutral/hype only, following SPEC and the manager's correction to the original task.
