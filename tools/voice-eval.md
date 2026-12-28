# Local emotion evaluation

Run inside `nix develop`:

```sh
./tools/voice-eval.sh --model /local/sensevoice-small.int8.onnx
./tools/voice-eval.sh --model /local/sensevoice-small.int8.onnx --assets /local/assets --full --cache /private/tmp/mope-voice-cache
```

The default check adds only short synthetic and rules tests and one engine test on a committed CMU ARCTIC clip (about 10 seconds in debug). Tests that need the external model are ignored in the regular check and print `SKIP` if run without `MOPE_SENSEVOICE_MODEL`. The script verifies the model's SHA-256 and enables the real-model tests when its path is supplied. It never downloads, records or writes audio, transcripts or model text. Only aggregate numbers are printed. The optional `--cache DIR` stores derived prosody numbers and the five emotion log-probabilities plus laughter probability, keyed by a window hash, in a temporary directory outside the repository. Atomic writes allow concurrent cache warming. Cache files contain no paths, speaker names, labels or text. Reuse the same directory for sweeps; remove it when the frontend or model changes. Cache hooks compile only into library tests. The paced CPU/lag run always disables the cache and rejects an inherited cache setting.

Local corpus layout (not shipped): `emo/meta.json` and 16 kHz mono 16-bit `emo/<id>.wav`, `esc/{laughing,keyboard_typing,mouse_click,breathing,coughing}-<0..29>.wav`, `arctic/<speaker>-<id>.wav`. The metadata reader selects only id, speaker and emotion label and discards all other fields. CREMA-D label strings are ANG/HAP/NEU/SAD, MELD integer labels are 0/3/4/5/6 for anger/joy/neutral/sadness/surprise. Fear and disgust are excluded, and speakers need at least fifteen labelled clips. No samples or identity labels are printed or saved.

## What the full run measures

- `corpus`: CREMA-D and MELD, first three seconds per clip, ten deterministic orders and causal
  per-speaker baselines. It reports before/after using the same denominators, including bootstrap
  decisions as neutral. Emotional coverage is any named mood on an emotional clip, right or wrong;
  precision is correct named emotion divided by all named predictions, including neutral false
  positives. Happy/hype count as one class. The acted gates are coverage >=45%, precision >=70%,
  neutral retention >=88% and balanced accuracy >=.45. MELD balanced accuracy must be >=.34;
  its neutral retention is printed without a gate. Basic gates remain unchanged.
- `response::streaming_response`: for each eligible report CREMA-D speaker, concatenate about
  40 s of their neutral clips, 8 s of happy, angry or sad clips, then 2 s neutral. Feed contiguous
  16 ms blocks through production `Emotion::process`, using the RMS speech proxy below. A hit is
  the right mood at any point in that ten-second response interval; median delay includes hits
  only. Delays use audio timestamps, without added inference/presentation latency. Separately run 40 s neutral followed by 68 s of the same emotion and 2 s neutral, measuring
  the final 8+2 s. This tests retention after 60 s of emotional speech. A matching mood already
  present at the response boundary has zero delay and is also counted in `already_active`.
  Each speaker/emotion has one deterministic trial per cost, not independent repeated trials.
  Stable file order, concatenation and looping are deliberate; these are not natural transitions.
  Both the old and new rules run at fixed 200 ms and 500 ms analysis costs. The aim for happy/hype
  and anger is >=60% hits with median <=4 s at normal cost. Sad and slow-PC results are reported
  even when they miss. No detector or baseline is trained on report speakers.
- `neutral_reading_and_cpu_paced`: three minutes for each of four report ARCTIC speakers, neutral
  sentences looped in real time through `Emotion::process`, at live measured cost. Basic and model
  runs are separate. There are no other measurements running during this CPU test. The mean gate
  is now <=4 changes/minute, no speaker >5, replacing 2.5/3 by the emo2 owner decision. Each speaker
  has only 74 to 82 s of unique speech looped to 180 s; the result resolves .33 changes/minute.
  Worst lag must remain <1 s and process CPU share averaged per instance <=20% of one core.
- `silence_returns_to_neutral`: after a real non-neutral mood, silence returns to neutral within
  12 s in both modes.
- `laughter_stream`: five-second ESC clips streamed at normal simulated cost. Recall >=70%,
  keyboard/mouse <=2%, breathing <=6%; speech-clip laughter <=2%.
- `live_pace_with_a_slow_model_drops_nothing_and_keeps_the_budget`: still in the regular check,
  six seconds through a bounded queue and a 250 ms classifier. Zero drops/gaps, lag <1 s, budget
  <=20%. New bootstrap, clear anger/sadness, smoothing and baseline-retention unit tests are
  synthetic and add no pacing or external model work to the regular check.

The script continues to the paced run even if a corpus/streaming assertion fails, and returns a
failure status after printing both sets of results. A missed target is not converted into a pass.

## Tune-only experiments

```sh
./tools/voice-eval.sh --model FILE --assets DIR --grid --cache /private/tmp/mope-voice-cache
```

`grid_experiment` reuses derived features and reports only CREMA-D tuning speakers and ARCTIC
awb/bdl/clb. MELD is reporting only. The grid tests sd floors, raw decision floors, relative
thresholds and calm-window baseline learning. Candidate reading uses `Emotion::process` on the
simulated clock. A tuning-only diagnostic checks whether loud/high prosody can rescue missed happy
clips; it found only 16 happy out of 39 extra triggers across ten orders, 41%, so no such rule ships.
No fitted classifier or new model/dependency was added. After warming the cache, the measured
final tuning grid took 24.23 s, excluding compilation. The initial inference pass takes longer.

The chosen half-probability-floor/calm-learning candidate has tuning coverage .551, named precision
.831, neutral retention .888; calm reading mean/max 2.89/4.00 changes/minute. The more aggressive
quarter-floor/.8-threshold candidate with calm learning reaches .673 coverage but .825 neutral
retention and reading 3.78/5.00, so it was rejected. Bootstrap falls from five to two windows,
smoothing from 1.5 to .5 s, and angry/sad entry from two to one analysed window. Relative thresholds
and sd floors stay the same. Basic retains the old baseline, bootstrap, smoothing and guards.

## Before/after report

Clip figures below include bootstrap as neutral on both sides. Historical shipped 22% naming was
on all clips after excluding bootstrap, so it is not the new emotional-coverage denominator.
All values are at sensitivity 1. The original floors had report-speaker exposure; an early
conservative emo2 candidate was also checked on report speakers before the final tune-only
ranking. These results should not be described as a pristine unseen benchmark.

| Report metric | Before | After |
|---|---:|---:|
| Acted emotional clips named | 25.3% | 49.6% |
| Acted right when named, includes neutral false positives | 89.9% | 86.9% |
| Acted neutral retained | 98.3% | 92.2% |
| Acted balanced accuracy | .428 | .573 |
| MELD balanced accuracy | .335 | .363 |
| MELD neutral retained | 82.7% | 62.2% |
| MELD right when named | 45.9% | 36.7% |

Normal-cost streaming initial happy/hype improves 5/8 at 3.360 s to 8/8 at 2.856 s; anger
8/8 at 3.360 s to 8/8 at 1.344 s. After 60 s of emotional speech, happy/hype improves 2/8 to
7/8 and anger 0/8 to 8/8, with zero medians for retained moods. Sadness is weaker, including a
6.864 s sustained median. The full table, 500 ms results and already-active counts are in
voice.md section 8 and `.factory-report.md`.

Laughter remains 22/30, with 0/30 keyboard/mouse/breath false positives, 1/30 coughs, and 0%
on report speech. Silence returns to neutral in 10.000 s in both modes.

| Mode | jmk changes/min | ksp | rms | slt | Mean | CPU/core per instance | Worst lag |
|---|---:|---:|---:|---:|---:|---:|---:|
| Basic | .67 | .67 | 0 | 0 | .33 | .29% | 79 ms |
| Model | 4.00 | 5.67 | 4.00 | 4.00 | 4.42 | 17.70% | 464 ms |

**Calmness target missed:** model mean 4.42 exceeds 4, and ksp 5.67 exceeds 5. The 4/5
assertions remain in place, and the full script exits 1 for this miss. In accordance with the
emo2 preference for visible emotion, the selected tuning-speaker settings are retained, with
86.9% named precision on acted report clips. No report-driven retuning or relaxed gate hides the
trade-off. CPU and lag pass unchanged limits; max model analysis was 452 ms, with 157 to 160
analyses per speaker. Basic remains unchanged. Paced wall times were 180.0 s basic and 182.3 s
model. These live readings use different speakers and cadence from the 2.89/min tuning replay.
Only 74 to 82 s of unique neutral speech per speaker is looped to three minutes.


## Limits

The RMS proxy is -50 dBFS per 16 ms block, not the T3 speech detector. Clips omit smoothing and
holds. Response streams concatenate labelled acted clips and have one ordering per speaker.
Sustained trials use happy, angry and sad separately; their zero delays can mean retained moods,
not a new recognition. CPU is measured on this host, not Windows hardware. Real streamer speech,
Windows cost and anti-cheat remain outside this run. The drop in conversational neutral retention
is a measured cost of the more visible rule, not evidence that ordinary talk is reliably classified.

## External model and terms, checked 2026-12-28

- SenseVoiceSmall by FunAudioLLM / FunASR, Alibaba Group. [Original weights](https://huggingface.co/FunAudioLLM/SenseVoiceSmall), [FunASR Model License v1.1 and commercial-use clarification](https://github.com/QwenAudio/SenseVoice/blob/main/MODEL_LICENSE.md). The clarification permits commercial use and converted/quantized derivatives, with source/author credit and the SenseVoiceSmall name retained.
- Third-party conversion: [csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17](https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17), repository revision `2365baeacb507f821a0c8120fcee3d484dba7a07`. Its card contains only an upstream source link and states no separate licence of its own. The supplied repository API snapshot has no licence tag. That does not establish redistribution terms for this converter's contributions. **Do not redistribute this file. The user downloads it separately from that source.** This task includes no voice pack, weights, token table or converter code.
- File: `model.int8.onnx` (named `sensevoice-small.int8.onnx` locally), SHA-256 `c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51`, verified against the supplied source copy. Direct sandbox downloads from that Hugging Face URL returned HTTP 404; the manager supplied a read-only local copy and licence/card snapshots instead.
- The frontend is an original Rust implementation of the specified Kaldi recipe, tested against `kaldi_native_fbank` on deterministic synthetic data. The small saved reference contains derived synthetic features, no recording. The model reference contains only five synthetic emotion log-probabilities and one laughter probability from ONNX Runtime. Runtime metadata supplies 560 mean/scale values; they are not copied from a token table.
- CMU ARCTIC permits use with attribution; ESC-50 is CC BY-NC, CREMA-D is ODbL, MELD is GPL-3.0 per the plan. These evaluation sources remain local and uncommitted. They are not redistributed with these tests.

## Runtime limits

The existing engine owns the emotion worker. This module lowers that worker and RTen's private one-thread pool below normal priority: utility QoS on macOS, THREAD_PRIORITY_BELOW_NORMAL on Windows. A macOS test reads back QoS and verifies that the parent thread is unchanged. Live analysis never sleeps. Each run's wall time is measured, and the next run starts no sooner than 5 times that cost after the previous start, and never sooner than 1 s. Only the newest 3 s are analysed. Skipped windows cost nothing, and blocks keep flowing, so a slow PC updates moods less often but never backs up the audio or the mouth. Model load time is charged to the schedule once, without stalling the stream. Fast WAV replay (`--fast`) and the evaluations use a simulated run cost of 200 ms, or 500 ms where stated, so their cadence does not depend on the machine. There is no inference on windows with less than 1.2 s of confirmed speech, including during initialization. Initialization checks the file type, exact size, SHA-256 and metadata; it runs no synthetic warmup inference. Calibration uses the same budget and model seam and leaves the active baseline unchanged until the engine installs a validated profile.

The public T1 contract supplies confirmed speech, not the provisional/held mouth gate, so silence uses the last confirmed-speech block. This can start silence decay up to the gate's hold interval earlier. A source-offset gap drops window audio, smoothing, consecutive guards and active mood/laugh, while preserving the speaker baseline. The engine separately discards stale-generation results on source faults. Missing/unusable supplied models return basic mode and `model_bad` at initialization. Basic mode is neutral/hype only, following SPEC and the manager's correction to the original task.
