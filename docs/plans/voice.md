# Voice and emotion engine: plan

Date: 2026-12-28. Status: proposal, no product code written.
Paths are as in `mope`. "Measured" means run for this plan on an M2 Pro Mac, unless it says Windows. The Windows
checks of 2026-12-28 are in [docs/windows-checklist.md](../windows-checklist.md) and are noted where they apply.

## Answer

One Rust program, `app/mope-voice`, with no DLL and no network code.

| Point | Choice |
|---|---|
| Capture | `cpal` 0.18.2, WASAPI shared mode, our own reconnect logic, `rubato` to 16 kHz mono |
| Mouth gate | Earshot opens the mouth quickly, Silero confirms or closes it |
| Mouth shape | 12 MFCCs against vowel and closed-mouth templates built from CMU ARCTIC. Calibration optional |
| Emotion | Voice prosody blended with SenseVoiceSmall int8, both measured against the speaker's own baseline |
| No model file | Prosody only ("basic"): neutral and hype. It cannot tell excited from angry |
| Model runtime | `rten` 0.28, pure Rust, built into the exe |

**What to expect.** The mouth can look good. Mood will be right for obvious emotion and often wrong for
ordinary talk. In our test, when the section 5 rules named an emotion it was the right one 68% of the time on acted
speech, but only 36% on conversational TV speech. So it must change mood rarely, fall back to neutral, and lose to a manual mood.

**Owner decisions: none block the work.** No money, account or non-commercial licence is needed.
Two costs to know about: the optional emotion file is a 239 MB file, and with it the voice program peaks at about 509 MB of RAM while voice is on (Windows, 2026-12-28; the Mac figure was 325 MB).

## 1. Audio capture

**Use `cpal` 0.18.2** (2026-08-16, Apache-2.0). One API covers Windows and the Mac dev machine.

- **Builds with mingw:** yes, measured. All its imports are Windows system DLLs.
- **Mode:** cpal always opens shared mode, so OBS and Discord can use the mic too. If another program holds
  the mic in exclusive mode, opening fails: report `busy` and retry.
- **Format:** capture gets no automatic conversion in cpal. Use `default_input_config()`, accept every sample format
  cpal can return, mix to mono, then resample to 16 kHz.
- **Stable id:** `Device::id()` is the Windows endpoint id and converts to and from text. Store that, never the name.
- **Default mic changes:** cpal 0.18.0 said it rerouted streams. 0.18.2 corrects this: the stream ends with
  `StreamInvalidated` and we must rebuild it. Only streams opened on "default" get this.
- **Unplug:** `DeviceNotAvailable`. Retry every 2 s. If the streamer chose a specific mic, wait for that mic and
  never switch to another one: that could open a mic they did not agree to.
- **Dead mic:** three seconds of exact zeros reports `silent` (mute switch, or Windows mic privacy setting).
- **Threads:** the audio callback only copies into an `rtrb` ring buffer. No allocation, locks or printing there.
- **WAV input:** `--wav file` uses `hound` and feeds the same path in real time, or `--fast` for tests.

Rejected: `wasapi` 0.29 (Windows only, needs a second Mac backend); IAudioClient3 low-latency mode (saves a few ms,
depends on the driver); capturing from OBS (needs a plugin).

Unverified: behaviour on real Windows hardware, and the error Windows gives when mic access is blocked.

## 2. Mouth

### Gate: is this speech?
Tested on 150 real recordings from ESC-50 (30 per type) and 42 phone-labelled human sentences.
Numbers are the share of time the mouth was wrongly open.

| Gate | Keyboard | Mouse | Breath | Cough | Vowel onset, median / p90 |
|---|---|---|---|---|---|
| Loudness + pitch | 45% | 29% | 37% | 31% | 28 / 62 ms (n=74) |
| Earshot > .5 | 9% | 8% | 25% | 28% | 26 / 53 ms |
| Silero > .3 | 0% | 0% | 2% | 10% | 47 / 68 ms |
| **Earshot > .9, Silero confirms** | **0%** | **0%** | **3%** | **14%** | **32 / 68 ms** |

The noise clips were scaled to 4 dB below speech peaks, which is harsher than a close mic. Bottom three rows: n=19
onsets. A hand-made gate passed my synthetic clicks and then failed on real ones, so tests must use real recordings.

Rule, every 16 ms:
1. Silero (32 ms chunks) above .3: open.
2. Otherwise Earshot above .9 opens provisionally for at most 48 ms. Stay open longer only if Silero is above .1.
3. Hold 80 ms after the last yes, then close.
4. Also require the level to be above `voiceGate`.

Both are MIT-compatible. Silero (2.2 MB, embedded) through `rten` matched ONNX Runtime to 0.000004 at 0.12 ms per chunk.

**Game audio:** neither detector can tell the streamer from voices coming out of speakers. The level gate helps;
headphones are the real fix. Tell the user so in the panel.

### Shape: which vowel?
Tested on CMU ARCTIC: 7 human speakers, 6,903 frames of connected speech. Average recall over five shapes, chance .20.

| Method | No calibration | Calibrated | Worst speaker, before / after |
|---|---|---|---|
| Formants (LPC F1/F2) | .62 | .64 | .44 / .58 |
| **MFCC templates** | **.65** | **.69** | **.44 / .65** |
| MFCC, calibrated with one vowel per shape (what we will ship) | .63 | .69 | .41 / .56 |

Rows 1 and 2 calibrate on half of a speaker's normal sentences. Row 3 uses only the calibration phones in the table below, mixed half and half with
the generic template. It is scored on half the sentences, so its uncalibrated figure differs slightly. Held vowels from a real person are unverified.

- Isolated synthetic words scored far higher (.73 and .93). Do not quote those: real speech is about .65 to .70.
- That is enough for a cartoon mouth, because loudness drives how far it opens and shapes blend smoothly.
- Calibration mostly rescues voices the generic templates fit badly, so offer it but do not require it.
- Build the templates from CMU ARCTIC, whose licence allows any use with attribution. Not from macOS `say` voices,
  whose licence we have not cleared for shipping.

**Shape names.** This is the only list. The protocol, calibration steps and section 7 all use the shape name.

| Shape (`v` order) | ARCTIC phones in the template | Calibration step: hold the sound in | Phones used to test calibration |
|---|---|---|---|
| `aa` | aa ah ae ay aw | "f**a**ther" | aa ah |
| `ih` | ih iy ey | "s**ee**" | iy |
| `ou` | uw uh w | "f**oo**d" | uw |
| `ee` | eh | "b**e**d" | eh |
| `oh` | ao ow | "g**o**" | ow |
| closed (not in `v`) | m, b, p: one template each | none, always generic | - |

`ih` and `ee` follow the usual VTuber names, which mislead: the sound in "see" is `ih`, and `ee` is the sound in "bed". The panel must show
the example word, not the shape name. `er` and all other phones are in no template; at run time they take the nearest one.

Vowel templates average the middle 40% of each phone lasting 50 ms or more. The m, b and p templates average the whole phone.

**Shape, every 16 ms:**
1. 512-sample Hann window, pre-emphasis .97, 26 mel bands 80 to 7600 Hz, log, DCT, coefficients 1 to 12.
2. Distance to a template is the sum of `((x - mean) / sd)^2`. `sd` is one shared set: the vowel templates' average variance, square-rooted.
3. `v` is `exp(-distance / 2)` over the five vowel shapes, normalised to sum 1, then smoothed over 40 ms.
4. If m, b or p is nearer than every vowel, the target opening is 0, even during the gate's 80 ms hold.
5. Otherwise the target is `(level - lo) / (hi - lo)`, clamped to 0..1. `lo` and `hi` follow the live rule below.
6. `open` moves to the target with a time constant of 20 ms up, 35 ms down. When the gate is closed the target is 0.
7. Last, the value sent is `open * voiceMouth`, clamped to 0..1. Nothing above sees `voiceMouth`.

**`lo` and `hi`, live.** Level is the RMS of the 512-sample window in dBFS. `lo` and `hi` are the 15th and 90th percentiles of a fading histogram:
1. 91 bins of 1 dB, centred on -90 to 0.
2. Start: total weight 62, spread evenly over the bins from `a` to `a + w`, where `w = (hi0 - lo0) / 0.75` and `a = lo0 - 0.15 * w`.
   Cold start uses `lo0` = -42 and `hi0` = -20. A saved profile only replaces those two numbers.
3. Update only on confirmed speech: Silero above .3 **and** level above `voiceGate`. Provisional and held frames do not count.
   Multiply every bin by `0.5^(1/1875)`, then add 1 to the frame's bin.
4. `lo` and `hi` are the first bins where the running total reaches 15% and 90%. If they are less than 12 dB apart, `lo = hi - 12`.

A frame is 16 ms, so the start counts as 1 s of speech and is soon outvoted: fast at first. After that the half-life is 30 s of speech: slow.

Measured on 7 unseen speakers, one unbroken stream each, cold start, with the gate and closed templates running. 0 dB means sentence peaks at -8 dBFS.

| Input level | Vowels past .3, first 3 s of speech (n about 50) | Vowels past .3, after 10 s (n about 1,150) | Median vowel peak, after 10 s | m / b / p below .15, after 10 s |
|---|---|---|---|---|
| -18 dB | 57% | 93% | .75 | 81% / 95% / 99% |
| -12 dB | 90% | 96% | .81 | 81% / 95% / 99% |
| -6 dB | 94% | 98% | .85 | 80% / 91% / 97% |
| 0 dB | 96% | 98% | .87 | 79% / 91% / 97% |
| +6 dB | 98% | 99% | .89 | 79% / 91% / 97% |

- After 10 s this is as good as knowing each speaker's true range in advance (within 1 point from -12 dB up).
- Without adapting, the same start values give 74% at -12 dB, and at +6 dB 83% of vowels sit at the maximum.
- At -18 dB part of the speech is under the default -50 dBFS gate. The meter should make that visible.
- A profile that is wrong by 12 dB (mic gain changed since) is back to 98 to 99% of vowels within 3 to 10 s of speech. A heavier start weight was
  much slower, so the profile gets the same weight as the cold start.
- **Weak spot:** if the input jumps 12 dB louder mid-stream, 88% of vowels sit at the maximum for the
  first 10 s of speech and 48% over the next 10 s, against 24% before the jump. The mouth still moves, but looks too wide.

**Closing on m, b and p, measured.** Loudness alone fails, so step 4 is required. Share of sounds where `open` fell below .15, on 7 unseen speakers:

| | m (119) | b (84) | p (84) | Vowels that still opened past .3 (690) |
|---|---|---|---|---|
| Loudness only | 19% | 40% | 77% | 100% |
| **With closed templates** | **79%** | **89%** | **95%** | **98%** |

Side effect: n, t, k and s also usually close the mouth (63% to 100%). That is acceptable on a cartoon. This test ran steps 1 to 6
without the gate and with each speaker's range known. The input-level table above has both added.

### Latency, sound to message
| Step | Median | p90 |
|---|---|---|
| WASAPI buffer (Microsoft documents 10 ms by default) | 5 | 10 |
| Resampler (estimate) | 3 | 4 |
| Analysis and gate (measured) | 32 | 68 |
| **Total** | **40 ms** | **82 ms** |

Median meets the 80 ms target; p90 is on the line. The overlay adds up to one frame.

Rejected: neural viseme model (no small, freely licensed, maintained one found, and it adds look-ahead);
OVRLipSync (Meta lists it as end of life); uLipSync itself (MIT, but Unity C#: we copy the idea, not the code).

## 3. Emotion

**Use both: prosody always, SenseVoiceSmall when its file is present.**

The emo2 revision favours visible emotion sooner: fewer bootstrap windows, faster smoothing,
one-window clear anger/sadness and a baseline that excludes expressive windows. Inference
windows, scheduling, CPU budget, laughter and the wire protocol are unchanged. See sections 5
and 8 for the rules, tuning split and before/after streaming measurements.

### Models compared
| Model | Code / weights licence | Monetised stream? | Size | Notes |
|---|---|---|---|---|
| **SenseVoiceSmall int8** | FunASR licence 1.1 + clarification | **Yes, stated outright**, with attribution | 239 MB | Emotion, laughter, cough and breath tags. zh, yue, en, ja, ko |
| emotion2vec+ base / large | FunASR licence 1.1 | Unclear: "reference and learning purposes only", and no clarification found | 1.1 / 1.9 GB (.pt) | No official ONNX found |
| audEERING wav2vec2 dim | CC BY-NC-SA 4.0 | **No** | 661 MB | Popular, non-commercial |
| Wav2Small | CC BY-NC-SA 4.0 | **No** | 0.1 MB | Ideal size, wrong licence |
| 3loi WavLM Odyssey | MIT | Weights yes. Trained on MSP-Podcast, which sells commercial licences (US$10,000) | 1.27 GB | Best published conversational valence here: CCC .577 |
| tiantiaf WavLM / Whisper | OpenRAIL, card says "no commercial use" | **No** | 1.3 / 6.2 GB | |
| superb HuBERT-base | Apache-2.0 | Yes. IEMOCAP data terms not checked | 378 MB | 4 classes, about 64% on acted data |
| Dpngtm wav2vec2-base | MIT | Yes. Training-set terms not checked | 378 MB, 90 MB 4-bit | Trained on acted speech only |
| zencastr laughter | MIT | Yes | 182 MB fp16 | Laughter only; SenseVoice already does it |

SenseVoice's clarification permits running it in ad-supported apps and shipping converted ONNX/INT8 weights, provided we
credit the source and authors and keep the name. For the third-party ONNX conversion we would ship, check its own terms too.

### Accuracy, measured
CREMA-D is acted (17 speakers). MELD is TV dialogue: closer to conversation, but still actors, with a laugh track and
labels made from video and text too. Results are for unseen speakers, using a small
trained classifier. They show what the features hold, not what we ship: section 5 has the shipped rules and their lower scores. AUC .50 is a coin flip.

| | Arousal AUC | Valence AUC | Balanced accuracy |
|---|---|---|---|
| Acted: prosody | .94 | .71 | .62 of 4 classes |
| Acted: SenseVoice | .97 | .91 | .85 |
| Acted: blend | .98 | .91 | .84 |
| Conversational: prosody | .63 | .63 | .27 of 5 classes |
| Conversational: SenseVoice | .67 | .72 | .36 |
| Conversational: blend | .69 | .73 | .36 |

- **Raw labels are useless.** SenseVoice mostly answers "unknown": taken literally it never found happy. Dropping
  `EMO_UNKNOWN` gave .66 on acted speech. Also comparing with the speaker's own average, plus a small trained classifier, gave .85.
- **Blending adds little accuracy** (.01 to .02). It is worth it because prosody is free, fast, and the fallback.
- **State of the art is also poor.** Top teams reach about .41 macro-F1 on eight classes of natural speech.
- **Laughter works:** 80% of real laughter clips flagged, 0% of keyboard, mouse, breath and cough clips at p > .5, and
  0.4% of TV speech clips.
- **Language:** only English was tested. Outside the five supported languages, expect the prosody part to carry it.

### Cost
SenseVoice through `rten`, 3 s window: 180 ms on one thread, 108 ms on two, peak memory 325 MB on the Mac. **Windows,
measured 2026-12-28 on a recorded speech file played in real time: peak memory 509 MB and 18.6% of one core with the
emotion file; 16 to 21 MB and 2 to 5% of one core without it.** The 20% budget below held on Windows with the file.
Protect the game regardless:
- one below-normal-priority thread, only when the last 3 s holds at least 1.2 s of speech
- analysis runs on an audio-time schedule, never on the audio path. After a run that cost `c`, the next may start `5c`
  after the previous start, and never sooner than 1 s. At about 200 ms that is one run a second (20% of a core); on a
  slow PC at about 500 ms, one run every 2.5 s
- processing a block never sleeps: blocks keep flowing and skipped windows cost nothing, so the mouth and the audio
  queue are never held up. Only the moods update more slowly
- the schedule uses each run's measured wall time, and evaluation replays use a fixed cost (200 or 500 ms), so the
  cadence is the same on every machine

### Privacy rule for this model
SenseVoice is a speech-to-text model, so its output contains the words spoken. Read only output rows 1 (emotion) and
2 (event), never decode the rest, and ship no token table. A test must check this.

## 4. Inference runtime

**Use `rten` 0.28** (MIT or Apache-2.0).

| Runtime | windows-gnu build | Result |
|---|---|---|
| **rten 0.28.0** | Yes, 52 s, 8.7 MB exe | Loads and runs SenseVoice int8 and Silero. Same top answer as ONNX Runtime on 54 of 54 frames |
| ort 2.0.0-rc.15, `load-dynamic` | Yes, 1.7 MB exe | Works, but needs the 20.6 MB `onnxruntime.dll`, which needs the Microsoft C++ runtime. Still a release candidate |
| tract 0.23.12 | Yes, 3 min 12 s, 41.5 MB exe | Builds; model not run |
| candle 0.11.1 | Not tried | Would mean re-implementing the model by hand |

`rten` is about 1.5 times slower than ONNX Runtime here (180 against 120 ms) and that is acceptable. If Windows proves
too slow, switch to `ort`: keep the model behind one small trait so only one file changes.
Individual `rten` output values differ from ONNX Runtime's by up to 14 on non-emotion rows; emotion probabilities differed by .02.

### Exactly what was run
In a scratch folder, one minimal crate per row:

    nix develop /Users/shu/Code/mope --command cargo build --release --target x86_64-pc-windows-gnu

Shell: rustc 1.101.0. `cpal`, `ort` (rc.13 and rc.15), `tract-onnx` and `rten` each built. A final crate with `cpal`, `rten`,
`rten-tensor`, `earshot`, `rubato`, `realfft`, `hound`, `rtrb` and `serde_json` together also built: one 9.6 MB exe. Its Mac build
listed microphones and loaded the SenseVoice file. No flake change was needed. The Windows exes were not run at the time. They were run on 2026-12-28; see the checklist.

## 5. Emotion to mood

**Moods:** `neutral`, `happy`, `hype`, `angry`, `sad`, `surprised`. Laugh is a separate short signal.

### Features and baseline

Analyse the newest 3 s on the cost schedule in section 3. Pitch uses 40 ms frames, 10 ms hops,
normalised autocorrelation, 70 to 400 Hz, peaks above .5 and levels within 25 dB of the window's
90th percentile. A window needs at least 1.2 s of confirmed speech. Missing pitch cannot become a
mood feature, but unvoiced laughter can still be detected.

| Feature | Value | Minimum sd |
|---|---|---|
| `loud` | mean level, dBFS | 1 |
| `pitch` | median pitch, semitones | .5 |
| `high` | 90th percentile pitch, semitones | .5 |
| `H S A N U` | `ln(p + .0001)` for happy, sad, angry, neutral, surprised | 1 for H/S/A/U; .5 for N |

`p` is the softmax over all columns of SenseVoice row 1, including unknown, never renormalised
among emotions. Fear, disgust and unknown cause no mood.

Use `z = (value - earlier_mean) / max(earlier_sd, minimum_sd)`. The current window never enters
its own baseline. In model mode two earlier usable windows suffice, replacing five. Before that,
return neutral. Saved calibration profiles retain their existing eight means and eight sds, their
five-window prior and validation; there is no profile migration.

The live model baseline learns mainly from calm windows. After bootstrap, skip the entire update,
including the variance and decay, when either:

- prosody arousal exceeds 1.5; or
- any of H/S/A/U exceeds 1.5 baseline sds and its raw probability exceeds .04/.10/.03/.04,
  respectively.

These learning floors stay separate from the lower decision floors below. Ordinary fluctuation
still teaches the baseline. Skipped expressive windows cannot inflate the sd or redefine a minute
of excitement as neutral. Accepted windows retain the 180 s half-life, counting their confirmed
speech intervals. Calibration fitting still uses all usable talk windows. Starting voice during
steady emotion can still seed an expressive baseline; the streaming test starts with calm speech.

### Scores

    prosodyArousal = (0.5*loud + pitch + high) / 2.5
    modelArousal   = (max(H, A, U) - max(S, N)) / 2
    arousal        = (prosodyArousal + modelArousal) / 2
    valence        = (H - max(S, A)) / 2

Basic mode uses prosody arousal and zero valence. Rules use unclamped scores; only the wire value
is clamped. Weights remain hand-set. No fitted classifier, model file or dependency was added.

### Model decisions

Divide relative thresholds by `voiceSense`. Choose the passing emotion with the largest margin
over its first relative threshold. Happy becomes hype above arousal .8, if hype is allowed.

| Mood | Relative condition | Minimum smoothed probability |
|---|---|---|
| happy | H > 1 | .02 |
| hype | happy won and arousal > .8 | .02 for H |
| angry | A > 1.2 and arousal > .5 | .015 |
| sad | S > 1.5 and arousal < -.5 | .05 |
| surprised | U > 1.5 | .02 |
| laugh | row 2 laughter probability > .5 | unchanged |

The absolute decision floors are halved from .04/.03/.10/.04. The sd floors and relative
thresholds are unchanged. Angry and sad now enter on one analysed window, replacing two.
Surprise lasts at most 1.5 s and must fall below U = .75 / sensitivity before rearming.

A prosody-only model-mode hype rescue was tested on tuning clips when the model decision was
neutral, requiring prosody arousal > 1.5, loud > 1 and high > 1. Only 16 of 39 extra triggers
were happy over ten orders, 41%; 11 were anger, 10 neutral and 2 sad. It is not enabled.

### Stability and intensity

Smooth each z-score and raw probability with `alpha = 1 - exp(-dt / .5)`, using elapsed audio time
between analysed windows. The first value is taken directly. This replaces the 1.5 s time
constant on top of the 3 s window. At a 1 s cadence alpha is .865 instead of .487. A slow machine
still uses its budgeted cadence; this change does not add inference.

Enter at each threshold E, leave below half of any required threshold or probability floor.
Hold a mood for `voiceHold`, default 4 s. A rival needs .4 more margin; surprise may interrupt.
Laughter lasts until the next analysed window plus 1 s. After 10 s without confirmed speech,
return neutral even during a hold. A source-offset gap clears window audio, smoothing, consecutive
guards, mood and laugh while preserving the speaker baseline.

    e(E)       = E / voiceSense
    part(x, E) = clamp((x - e(E)/2) / e(E), 0, 1)
    fade       = 1 through 3 s silence, then exp(-(silence - 3)/4), zero from 10 s

Happy uses `part(H, 1)`, model hype the smaller of that and `part(arousal, .8)`, anger
`part(A, 1.2)`, sad `part(S, 1.5)`, surprise `part(U, 1.5)`. Multiply by fade. Neutral is zero.

### Basic mode

Basic remains neutral/hype only. Hype requires prosody arousal > 1 / sensitivity for three
consecutive analysed windows. Leaving uses half the threshold. Its five-window bootstrap,
all-window baseline learning, 1.5 s smoothing, zero valence and lack of laugh are unchanged.
Excitement can be anger; prosody cannot reliably distinguish the two.

### Evaluation and selection

`tools/voice-eval.sh --grid --cache /private/tmp/mope-voice-cache --model FILE --assets DIR`
compares derived numeric features without rerunning inference on every sweep. CREMA-D speakers
use the existing fixed hash split; ARCTIC tuning speakers are awb/bdl/clb. New settings were chosen
using those tuning speakers only. MELD is reporting only, never a fitting or selection source.
An early held-out check of the conservative candidate was visible; it did not supply the final
parameter ranking. The old evaluation also acknowledged reporting-speaker exposure when its
original floors were chosen, so this is not a pristine new benchmark.

The selected candidate keeps sd and relative floors, halves decision probability floors, uses
1.5 sd calm-learning guards, two baseline windows, .5 s smoothing and one-window anger/sad entry.
On tuning clips it names emotion on 55.1% of emotional clips, with 83.1% named precision and
88.8% neutral retention. Simulated calm reading averages 2.89 changes/minute, max 4.00. The
lower-threshold, quarter-probability candidate with calm learning reaches 67.3% coverage but
82.5% neutral retention and 3.78 changes/minute, max 5.00, so it was rejected.

Clip coverage counts non-neutral predictions on emotional clips, including mistakes. Precision
is correct emotional predictions divided by **all** non-neutral predictions, including false
positives on neutral. Happy and hype are one class. Ten fixed causal clip orders include bootstrap
windows as neutral decisions. The old published 22% was naming on all clips after excluding
bootstrap; compare the before/after rerun in section 8, which uses the same new denominator on
both sides. Clip scores omit smoothing and holds; streaming response runs `Emotion::process`.

**Calibration (optional, about 25 s):** stay quiet 3 s; talk normally 10 s; then hold the five sounds in the section 2 table for 2 s each.
It saves only numbers: noise level, `lo` and `hi`, five vowel templates (each half generic, half theirs), and mean and sd of the features.
A step with too little signal is repeated. A bad result keeps the old profile.

**Streamer controls:** mic, mouth size, noise gate, moods on or off, mood sensitivity, hold time, a switch per mood, calibrate, reset.

## 6. Protocol

All messages are one JSON object per line or frame, under 256 bytes unless noted. Numbers have at most two decimals.

### Starting mope-voice
- `mope-voice --list` prints one `mics` line and exits. It opens no stream.
- `mope-voice --mic default|<id> [--model <file>]` runs until stdin closes.
- `--wav <file> [--fast]` replaces the mic.

Changing the mic restarts the program. Other settings go over stdin, so the baseline is not lost.

### mope -> mope-voice (stdin)
| Message | When |
|---|---|
| `{"t":"tune","gate":-50,"mouth":1,"mood":1,"sense":1,"hold":4,"allow":["happy","hype","angry","sad","surprised","laugh"]}` | at start and on change |
| `{"t":"profile","data":{...}}` | at start, if one is saved. Up to 4 KB |
| `{"t":"calibrate","op":"start"}` or `"cancel"` | from the panel |

### mope-voice -> mope (stdout)
| Message | Range | Rate |
|---|---|---|
| `{"t":"ready","emotion":"model"}` | `model` or `basic` | once per stream opened |
| `{"t":"mouth","open":0.62,"v":[0.7,0.1,0,0.2,0]}` | `open` 0..1; `v` is aa, ih, ou, ee, oh (section 2 table), each 0..1, sum 1. A closed mouth is `open` 0, whatever `v` says | on change, at most every 32 ms. Opening and closing are sent at once |
| `{"t":"mood","mood":"happy","level":0.7,"arousal":0.4,"valence":0.6}` | `level` 0..1; others clamped to -1..1. In `basic`, `mood` is only `neutral` or `hype` and `valence` is 0 | on change, and every 1 s while not neutral |
| `{"t":"laugh","on":true}` | never sent in `basic` | on change |
| `{"t":"meter","db":-31,"noise":-62,"speech":true}` | -90..0 | 10 a second |
| `{"t":"calib","step":"quiet","left":2.1,"ok":true}` | `quiet` `talk` `aa` `ih` `ou` `ee` `oh` `done` `failed` (section 2 table) | 5 a second while calibrating |
| `{"t":"profile","data":{...}}` | numbers only, up to 4 KB | after calibration |
| `{"t":"fault","code":"lost"}` | `none` `no_mic` `lost` `busy` `denied` `silent` `model_bad` | on change |
| `{"t":"mics","list":[{"id":"...","name":"...","default":true}]}` | up to 32 items, 16 KB | `--list` only |

`mope` drops any line that breaks these ranges, as `tracking.rs` does now, with a larger limit for `profile` and `mics` only.

### mope -> overlay
- `mouth`, `mood` and `laugh`, unchanged.
- `{"t":"hush"}` when voice stops for any reason: close the mouth, end the laugh, forget the voice mood. Do not reuse `release`, which lets go of held keys.
- The overlay does the same reset **itself** when its socket closes, because no `hush` can arrive then. It also does it on a `state` with `voice` false, in case
  it missed the `hush`. Closing the socket still releases the keys, as today.
- `{"t":"state","kb":false,"mouse":false,"voice":false}`: `voice` is new. Never saved.

### mope -> panel
`state`, `mood`, `laugh`, `meter`, `calib`, `fault`, `ready`, and:

    {"t":"mics","list":[...],"selected":"default"}
    {"t":"voiceprofile","saved":true}

Mic names can contain a person's name, so `mics` goes to panels only and is never logged. The profile data itself never goes to a page.

### What mope resends
On every connect, and again when a page has fallen too far behind (`server.rs` uses the same snapshot for both). In this order:

| | Overlay | Panel |
|---|---|---|
| `config`, then `state` | always | always |
| last `mood`, then last `laugh` | if voice is on | if voice is on |
| `presets` | - | always, as today |
| last `ready` | - | if voice is on and one has arrived |
| last `fault` | - | always. `none` if there is none |
| `mics` | - | always: the last known list, with `selected`. Empty until a panel has asked |
| `voiceprofile` | - | always |

- `mood` and `laugh` are sent even when neutral or off, so a page that fell behind drops a stale one. Before the first real one, send
  `{"t":"mood","mood":"neutral","level":0,"arousal":0,"valence":0}` and `{"t":"laugh","on":false}`.
- `mouth`, `meter` and `calib` are not resent. The next one arrives within a fraction of a second.
- `mope` forgets the last `mood`, `laugh` and `ready` when voice stops. It keeps the last `fault`, so the panel can say why it stopped.
- Connecting never starts `mope-voice`. The panel sends `{"t":"mics"}` when its voice section opens, and only that runs `mope-voice --list`.
- Two existing tests count the snapshot frames (2 and 3) and must be updated.

### Panel -> mope
    {"t":"voice","on":true}
    {"t":"mics"}
    {"t":"mic","id":"default"}
    {"t":"calibrate","op":"start|cancel|reset"}
    {"t":"set","patch":{"voiceHold":6}}

### Config fields
| Field | Range | Default |
|---|---|---|
| `mood` | adds `neutral` `happy` `angry` `surprised` to `auto` `sad` `hype` `sleep` | `auto` |
| `voiceMouth` | 0.3 to 2 | 1 |
| `voiceGate` | -70 to -20 dBFS | -50 |
| `voiceMood` | 0 or 1: does voice change the mood | 1 |
| `voiceSense` | 0.5 to 2; divides the mood thresholds | 1 |
| `voiceHold` | 1 to 20 s | 4 |
| `voiceAllow` | `{happy,hype,angry,sad,surprised,laugh}`, each 0 or 1, merged by key | all 1 |

The mic id and calibration profile are stored in `Settings`, beside the token, **not** in `Config`: `Config` is copied into presets
and into the exported HTML file.

**Upgrade trap, confirmed in the code.** `Config` has no serde defaults. Adding a field makes every existing `settings.json` fail to parse; it is
then set aside and a new token is created, which breaks the streamer's OBS URL. Put `#[serde(default)]` on both `Config` and the
new `Settings` fields, and test with a real old file.

### Which mood wins
1. Manual mood (anything but `auto`). The mouth and laugh still follow the voice.
2. Asleep: only in `auto` after `sleepAfter`. Speech counts as activity and wakes him.
3. Voice mood, if voice is on, `voiceMood` is 1 and the mood is not neutral.
4. Keyboard hype, exactly as today (`inp.heat > .95`). So calm speech plus fast typing still gives hype, but typing never overrides angry or sad.
5. Neutral.

## 7. Character

Everything new is a separate object, hidden until a voice message arrives. Do not touch `B.m` (smile, frown, open): `tick()`
shows and hides everything in it by name. Do not call `Math.random` for the new motion, or the screenshots stop matching.

**Mouth.** One dark shape with a tongue and a top row of teeth, replacing the smile only while `open` > .08.

Shape names are those in the section 2 table.

| Shape | Width | Height | Look |
|---|---|---|---|
| closed | - | - | today's smile |
| aa | 1.0 | 1.2 | tall oval, tongue |
| ih | 1.2 | .5 | wide, teeth |
| ou | .5 | .6 | small round |
| ee | 1.25 | .75 | wide, teeth and tongue |
| oh | .75 | 1.0 | round |

Sizes multiply today's open mouth (.095 x .1), then scale by `open`. Blend with the five weights.
`mope-voice` already smooths `open`, so ease by at most 25 ms here, both ways: a slow close would hide m, b and p.
The mouth sits just above the sweater collar in the reference image, so fix the bottom lip, grow upwards, and lift the head by up to .04 while he talks.

| Mood | Face | Body and extras |
|---|---|---|
| happy | cheeks up, eyes curve closed now and then, mouth corners up | soft sway, light blush |
| hype | today's hype, wide eyes, big open smile | today's hop, stronger with `level` |
| angry | brows down and in, lids half down, wide mouth with teeth | leans forward, small shake, puff of steam, cat's ears back |
| sad | today's sad, brows up in the middle | today's cloud, slower breathing |
| surprised | brows high, lids gone, small round mouth | quick jump back, glasses bounce, cat looks at him |
| laugh | eyes shut in arcs, wide open mouth | shoulders bounce about 5 times a second, head back |

- **Brows** are new. The fringe and glasses fill that area, so draw them in front of the hair, cartoon style. Hidden when neutral.
- **Talking motion** is most of the VTuber feel: head nods on loud syllables, slight tilt that changes between phrases, body follows a moment later.
- Scale every mood by `level` (a manual mood counts as 1) and blend over about 250 ms. Typing paws, blinking and glasses keep working in every mood.
- All 9 outfits must be checked: hats and the hoodie can cover brows.

These proportions are a design proposal and have not been drawn. The owner should approve screenshots before merge.

## 8. Test plan

No person needed. `cargo test` uses small committed clips; the larger sets run from a script and are never committed.

| Clip source | Licence | Use |
|---|---|---|
| CMU ARCTIC, about 20 clips | Any use, with attribution | Committed. Visemes, onset, templates. Keep test speakers out of the templates |
| Generated tones, silence, clicks | ours | Committed. Edge cases only |
| macOS `say` | made at test time, not committed | Quick development checks only: scores run high |
| ESC-50 | CC BY-NC | Download for local tests only. Keyboard, mouse, breath, cough, laughter |
| CREMA-D (ODbL), MELD (GPL-3.0) | | Download for local tests only. Emotion |

| Check | Pass | Measured in the prototype |
|---|---|---|
| Vowel shapes, average recall, unseen speakers | >= .60, worst >= .40 | .65, .44 |
| Same, calibrated with one vowel per shape | >= .65, worst >= .50 | .69, .56 |
| `open` falls below .15 on m / b / p | >= 70% / 80% / 85% | 79% / 89% / 95% |
| Vowels that open past .3 | >= 95% | 98% |
| Cold start, live range, after 10 s of speech, input at -12 / -6 / 0 / +6 dB: vowels past .3 | >= 93% at each | 96% / 98% / 98% / 99% |
| Same: median vowel peak | .75 to .95 at each | .81 / .85 / .87 / .89 |
| Same: m, b, p below .15 | >= 70% / 80% / 85% at each | worst level 79% / 91% / 97% |
| Cold start, first 3 s of speech, same four levels: vowels past .3 | >= 85% at each | 90% / 94% / 96% / 98% |
| Saved profile wrong by +12 or -12 dB, speech from 3 to 10 s: vowels past .3 | >= 93% | 99% / 99% |
| `voiceMouth` 2 or .5 on the same clip | exactly the `voiceMouth` 1 output times 2 or .5, clamped | by design |
| Vowel frames with the mouth open | >= .95 | .99 |
| Keyboard and mouse: mouth open | <= 2% of time | 0% |
| Breath: mouth open | <= 6% | 3% |
| Onset, analysis only | 42-clip protocol: median <= 50 ms, p90 <= 80 ms | Prototype: 32, 68. T3: 46.0 / 72.5 ms (n=19); continuous stream: 50.8 / 81.6 ms (n=76, report only). Owner raised median limit from 45 ms: 1 ms is within the noise of 19 onsets; estimated full path 5 + 3 + 46 = 54 ms, inside the 80 ms goal |
| Laughter clips flagged | >= 70% | 73% (22 of 30 ESC laughing clips, streamed through `laughter_stream`, normal cost); keyboard 0 of 30, mouse 0 of 30, breathing 0 of 30, coughing 1 of 30 |
| Laughter on speech clips | <= 2% | 0% (CREMA-D and MELD clips, report and tune speakers) |
| Model on acted clips: balanced accuracy | >= .45 | .573 report speakers, bootstrap included |
| Model on acted emotional clips: named coverage / named precision | >=45% / >=70% | 49.6% / 86.9% |
| Model on acted clips: neutral stays neutral | >= .88 | .922 report speakers |
| Model on conversational clips | balanced accuracy >= .34; report neutral retention honestly | balanced .363, named precision .367, neutral retained .622; before .335 / .459 / .827 |
| Basic on acted clips: hype on angry or happy clips | >= 20% | 25.4%, bootstrap included |
| Basic on acted clips: hype on neutral or sad clips | <= 3% | .1% report speakers |
| Basic on conversational clips: hype on neutral clips | <= 10% | 5.2%, bootstrap included |
| Basic: moods other than neutral and hype, any `laugh`, or valence not 0 | none | by design |
| Formulas in section 5, steps 1 to 3 | fixed z-score inputs give hand-worked answers | unit tests `formulas_unclamped`, `sensitivity_divides_thresholds_once` pass |
| `level`, hand-worked | the examples below, to two decimals | unit test `level_examples` passes |
| Socket closes during a mood, an open mouth and a laugh | overlay returns to the voice-off picture without a `hush`; keys released | not measured |
| Snapshot on connect | exactly the frames and order in section 6, for both roles, voice on and off | not measured |
| Mood changes on neutral reading, live, real time, 3 minutes per report speaker | Mean <=4/minute, no speaker >5/minute, relaxed from 2.5/3 for emo2 | Final model mean 4.42, max 5.67: FAIL. Previous live model means were 2.17, 1.83 and 1.92; simulated before mean/max 2.00/2.33 at 200 ms. Only 74 to 82 s of unique speech per speaker is looped to 180 s; later episodes are not independent |
| Any mood after silence | neutral within 12 s | 10.0 s in both modes, after real speech |
| Emotion thread, live, real time | <= 20% of one core, per instance | **17.7% model, .29% basic** in the final arm64 macOS release run, four instances; both under 20%. Maximum model analysis 452 ms. Historical M2 Pro run: 19.0% model, .5% basic. Windows, 2026-12-28: 18.6% model and 2 to 5% basic, on a recorded speech file played in real time |
| Live path with a slow model: no drops, no gaps, bounded lag, budget | 0 dropped, 0 gaps, lag < 1 s, <= 20% | Committed test `live_pace_with_a_slow_model_drops_nothing_and_keeps_the_budget` (250 ms classifier, 6 s paced): passes. Final paced reading worst lag .464 s; blocks are queued on the worker thread, so the lag is the analysis time in the single-thread test |
| Voice off: screenshots | pixel-identical to baseline | not measured |

### Emo2 before/after, sensitivity 1

The two rules are rerun with the same corpus and clock. Clip scores average ten deterministic
orders. The report half contains 176 acted clips, including 135 emotional and 41 neutral clips,
and 260 conversational clips. Every bootstrap clip counts as neutral. Historical .452 / 22%
figures excluded bootstrap and used naming on all clips; they are not the same denominator.

| Clip metric, report speakers | Before | After |
|---|---:|---:|
| Acted emotional coverage | 25.3% | 49.6% |
| Acted named precision | 89.9% | 86.9% |
| Acted neutral retained | 98.3% | 92.2% |
| Acted balanced accuracy | .428 | .573 |
| MELD balanced accuracy | .335 | .363 |
| MELD neutral retained | 82.7% | 62.2% |
| MELD named precision | 45.9% | 36.7% |

The conversational neutral loss is a measured trade-off for more visible emotion. Selection used
CREMA-D and ARCTIC tuning speakers only; MELD supplied no fitted weights or thresholds. The
original rules had report-speaker exposure, and an early conservative emo2 report was visible
before the final tune-only ranking. These are useful local regression measurements, not a
pristine independent generalisation claim.

Streaming response uses 40 s neutral + 8 s labelled emotion + 2 s neutral per speaker/emotion.
A second trial uses 40 s neutral + 68 s labelled emotion + 2 s neutral and scores only its final
8+2 s. Clips are concatenated in stable order and looped in memory as needed. Both 200 and
500 ms run-cost clocks go through `Emotion::process`; the speech proxy is per-block -50 dBFS
RMS. Delays use audio timestamps, without an added inference/presentation latency. There is one trial per report speaker per emotion/cost, not repeated independent trials.
A hit means the matching mood appears during the emotional part or within 2 s after. Happy/hype
are one match; medians exclude misses. Already active matching moods count at zero delay and
are printed separately, especially in the sustained trial. See `tools/voice-eval.md` for commands.

| Run cost | Prior emotion | Mood | Before hits; median s | After hits; median s |
|---:|---:|---|---:|---:|
| 200 ms | 0 s | happy-or-hype | 5/8; 3.360 | 8/8; 2.856 |
| 200 ms | 0 s | angry | 8/8; 3.360 | 8/8; 1.344 |
| 200 ms | 0 s | sad | 1/8; 4.368 | 5/8; 2.352 |
| 200 ms | 60 s | happy-or-hype | 2/8; 0.000 | 7/8; 0.000 |
| 200 ms | 60 s | angry | 0/8; n/a | 8/8; 0.000 |
| 200 ms | 60 s | sad | 0/8; n/a | 5/8; 6.864 |
| 500 ms | 0 s | happy-or-hype | 5/8; 4.736 | 6/8; 2.224 |
| 500 ms | 0 s | angry | 8/8; 4.736 | 8/8; 2.224 |
| 500 ms | 0 s | sad | 2/8; 7.248 | 4/8; 3.480 |
| 500 ms | 60 s | happy-or-hype | 5/8; 2.512 | 7/8; 0.000 |
| 500 ms | 60 s | angry | 1/8; 0.000 | 8/8; 0.000 |
| 500 ms | 60 s | sad | 0/8; n/a | 4/8; 0.000 |

Each cell is hits out of eight report speakers, followed by median audio-time delay among hits.
At normal cost, new happy/hype and anger both hit 8/8 with medians below 4 s. After 60 s,
happy/hype hits 7/8 and anger 8/8; seven trials of each were already active at the boundary.
Zero median means retention, not instantaneous fresh recognition. At slow cost the corresponding
sustained counts are 7/8 and 8/8, with six already active in each group. Sadness remains weaker:
5/8 initial hits and a 6.864 s sustained median at normal cost, 4/8 hits at slow cost.

Final laughter: 22/30 laughing clips, 0/30 keyboard, 0/30 mouse, 0/30 breathing, 1/30 coughing.
Laughter on report speech is 0%. Silence returns to neutral in 10.000 s in both modes.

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


`level` examples. Values are after smoothing, and silence is 0 s unless stated:

| Mode, mood | `voiceSense` | Input | Working | `level` |
|---|---|---|---|---|
| model, angry | 1 | A = 1.5 | (1.5 - .6) / 1.2 | .75 |
| same, 5 s of silence | 1 | A = 1.5 | .75 x exp(-2/4) = .75 x .607 | .45 |
| model, angry | 2 | A = .8 | (.8 - .3) / .6 | .83 |
| model, hype | 1 | H = 1.3, arousal = .92 | min((1.3 - .5) / 1, (.92 - .4) / .8) = min(.8, .65) | .65 |
| model, happy, during a hold | 1 | H = .4 | (.4 - .5) / 1 is below 0 | 0 |
| basic, hype | 1 | prosodyArousal = 1.1 | (1.1 - .5) / 1 | .60 |
| any mood, 10 s of silence | any | any | fade is 0, mood is neutral | 0 |

Also test: output contains only the allowed keys and types; no transcript, file path or mic name on stderr; stdin close ends the program within 500 ms;
`mope.exe` and `mope-input.exe` import no audio API; `mope-voice.exe` imports none of the six input APIs.

**Only a person at the PC can check:** unplugging the mic, changing the default mic, OBS and Discord sharing it, exclusive mode, blocked mic access, CPU
next to a game, lip-sync by eye in a recording, and whether anti-cheat objects.

## 9. Tasks

The finished work lands in `/Users/shu/Code/mope` as branch `voice`.
Import of the `mope` tree must land first. Then T1; T2 to T6 can run side by side; T7 and T8 last. Paths without a folder are in `app/mope-voice/`.

| # | Task | Owns | Needs | Proof |
|---|---|---|---|---|
| T1 | Contract. **Stubs** with fixed signatures: `audio`, `mouth`, `emotion`. **Finished code:** program start, engine, calibration, messages. Section 6 goes into the spec | `docs/SPEC.md`, `CLAUDE.md`, `app/Cargo.toml`, `app/Cargo.lock`, `Cargo.toml` with all dependencies, `src/main.rs`, `src/wire.rs`, `src/engine.rs`, `src/calib.rs`. Creates `src/audio/mod.rs`, `src/mouth/mod.rs`, `src/emotion/mod.rs`, then hands them to T2, T3 and T4 | import | Builds for Mac and Windows. A test for every message. Exits when stdin closes. Engine and calibration tests with fake modules, listed below |
| T2 | Capture: mic list, stream, reconnect, resample, WAV input, faults | `app/mope-voice/src/audio/` | T1 | WAV in at 44.1 and 48 kHz gives the same tone at 16 kHz; fake-device tests for lost, busy and default change; Mac mic runs 10 minutes |
| T3 | Mouth: gate, MFCC, templates, live `lo` and `hi`, fitting a vowel template from given frames | `src/mouth/`, `assets/silero_vad.onnx`, `assets/vowels.json`, `tests/mouth.rs`, `tests/clips/`, `tools/voice-templates.py` | T1 | Mouth rows of section 8, including the four input levels |
| T4 | Emotion: prosody, SenseVoice features and tags, baseline, mood rules, `level` | `src/emotion/`, `tests/emotion.rs` | T1 | Emotion rows of section 8, including the `level` examples; missing and corrupt model both give `basic`; no text decoded |
| T5 | Server: child runner shared with tracking, voice child, routing, config, upgrade | `app/mope/src/{child,voice,tracking,app,protocol,config,settings,main,export}.rs` | T1 | Existing tests pass; fake child tests as in `tracking.rs`; old `settings.json` keeps its token; voice off at launch; stopping voice does not release keys; export holds no mic id; snapshot matches the section 6 table |
| T6 | Character: mouth, brows, moods, talking motion, mood order | `overlay/index.html`, `overlay/options.js` | T1 | `tools/shots.mjs`: voice-off shots identical; sheet of 6 moods x 6 mouths x 9 outfits for owner approval; `hush`, a closed socket, and `state` with `voice` false each return to baseline |
| T7 | Panel and mock: voice section, meter, calibration, fake voice | `overlay/panel.html`, `tools/mock-server.mjs` | T5, T6 | Works at 300 px; switch shows server state; every fault has a plain message; calibration shows example words; in `basic` the unavailable moods are disabled with the reason |
| T8 | Evaluate, package, Windows check | `tools/voice-eval.*`, `README.md`, `licences/`, emotion file | all | Section 8 table filled in; person's checklist done on Windows |

**T1 in detail**

| File | State after T1 | What it does |
|---|---|---|
| `src/audio/mod.rs` | stub | List mics; open a mic or WAV and deliver 16 kHz mono in blocks of 256 samples; report faults |
| `src/mouth/mod.rs` | stub | Take one block, return `open`, `v`, level, noise and confirmed-speech. Accept tune values and a saved profile. Fit one vowel template from blocks; report noise, `lo` and `hi` |
| `src/emotion/mod.rs` | stub | Take blocks plus the speech flag, return mood, level, arousal, valence and laugh when they change. Accept tune values and a saved profile. Report feature means and sds. Say whether it runs as `model` or `basic` |
| `src/engine.rs` | finished | Moves audio to mouth and emotion and results to stdout, at the rates in section 6. Applies `tune`. Keeps slow emotion work off the mouth's thread |
| `src/calib.rs` | finished | Runs the steps, repeats weak ones, handles cancel, and builds, checks and loads the one combined profile from the mouth and emotion parts |
| `src/main.rs` | finished | Arguments, stdin, stdout, exit |

T1 tests with fake modules: a full calibration gives the seven steps in order, then `done` and one `profile` under 4 KB; a weak step repeats; cancel and failure keep the old
profile; a profile saved and loaded is unchanged; `tune` reaches both modules without a restart; a slow fake emotion module does not delay `mouth` lines;
`mouth` obeys its rate limit but sends opening and closing at once.

T2, T3 and T4 replace the stub bodies and may add files beside them. They do not change a signature or any file T1 owns; if one is wrong, it goes back to T1.

Notes for whoever does them:
- **T3 before T4 if only one agent is free.** The mouth is the larger visible win, and it works without the model.
- **T4 needs the feature recipe:** 80 mel bins, 25 / 10 ms, Hamming, no dither, samples at 16-bit scale, stack 7 frames every 6, then the mean and scale in
  the ONNX metadata; inputs `language` 0 and `text_norm` 15. Compare with a saved reference: a wrong recipe still gives plausible answers.
- **T5:** `tracking.rs` runs one child and its `finish` resets the whole state. Voice needs its own child and its own state.
- **T8, emotion file:** a separate zip with `sensevoice-small.int8.onnx`, its licence, attribution and checksum, unzipped beside the exe. Mope never downloads
  anything itself. Tested file, SHA-256: `c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51`.

## Known from the earlier OBS test on Windows
Reported as passed by the project owner's side; not re-run for this plan. It used `mope` without voice.
- The overlay is transparent in OBS.
- Scene and colour changes show live.
- The Browser Source passes the socket's Origin check. The voice messages use the same socket, so they need no change there.

## Unverified
- On Windows, from 2026-12-28: live speech through a real microphone (the mic reported `silent`, most likely muted on the device); unplugging the mic; changing the default mic; sharing with OBS and Discord; exclusive mode; blocked mic access; CPU next to a game; anti-cheat. Results and steps are in [docs/windows-checklist.md](../windows-checklist.md). The Windows CPU and memory figures, the file, the exit on stdin close and the voice-off check are now measured.
- Lip-sync delay through OBS. If OBS delays the mic, the mouth may lead the sound; a delay setting could be added later.
- Emotion on real streamer speech, in any language but English, or over a long session. Samples were small: 738 and 531 clips.
- Section 5 on live 3 s windows with smoothing, holds and guards: the scores are one decision per clip. Also the look of everything in section 7.
- Closing on m, b and p after the overlay's own easing is added, and calibration from vowels a person holds on purpose.
- The first 3 s of speech rest on few sounds: about 50 vowels, 7 to 16 p, and almost no m or b.
- Terms of the third-party ONNX conversion, and of the training data behind the superb and Dpngtm models.

## Sources
- cpal 0.18.2 changelog and WASAPI source: https://docs.rs/crate/cpal/0.18.2/source/CHANGELOG.md
- Windows audio buffers: https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/low-latency-audio
- rten: https://github.com/robertknight/rten ; ort: https://docs.rs/crate/ort/2.0.0-rc.15 ; ONNX Runtime 1.32.0: https://github.com/microsoft/onnxruntime/releases
- Earshot: https://github.com/pykeio/earshot ; Silero VAD: https://github.com/snakers4/silero-vad
- uLipSync: https://github.com/hecomi/uLipSync ; OVRLipSync status: https://developers.meta.com/horizon/documentation/unity/audio-ovrlipsync-viseme-reference/
- SenseVoice licence clarification: https://github.com/QwenAudio/SenseVoice/blob/main/MODEL_LICENSE.md ; card: https://huggingface.co/FunAudioLLM/SenseVoiceSmall
- SenseVoice ONNX conversion: https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17
- FunASR licence: https://github.com/modelscope/FunASR/blob/main/MODEL_LICENSE ; emotion2vec+: https://huggingface.co/emotion2vec/emotion2vec_plus_base
- audEERING: https://huggingface.co/audeering/wav2vec2-large-robust-12-ft-emotion-msp-dim ; Wav2Small: https://huggingface.co/audeering/wav2small
- 3loi WavLM: https://huggingface.co/3loi/SER-Odyssey-Baseline-WavLM-Multi-Attributes ; MSP-Podcast terms: https://ecs.utdallas.edu/research/researchlabs/msp-lab/MSP-Podcast.html
- tiantiaf: https://huggingface.co/tiantiaf/wavlm-large-msp-podcast-emotion-dim ; superb: https://huggingface.co/superb/hubert-base-superb-er
- Dpngtm: https://huggingface.co/Dpngtm/wav2vec2-emotion-recognition ; zencastr: https://huggingface.co/zencastr/laughter-detection
- Interspeech 2025 naturalistic emotion challenge entry: https://arxiv.org/html/2506.10930v1
- CMU ARCTIC: http://festvox.org/cmu_arctic/ ; ESC-50: https://github.com/karolpiczak/ESC-50 ; CREMA-D: https://github.com/CheyneyComputerScience/CREMA-D ; MELD: https://github.com/declare-lab/MELD
