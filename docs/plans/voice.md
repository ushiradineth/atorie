# Voice and emotion engine: plan

Date: 2026-12-28. Status: proposal, no product code written. Written before the app was renamed; names are as
they are now.
Paths are as in this repository. "Measured" means run for this plan on an M2 Pro Mac, unless it says Windows. The Windows
checks of 2026-12-28 are in [docs/windows-checklist.md](../windows-checklist.md) and are noted where they apply.

## Answer

One Rust program, `app/atorie-voice`, with no DLL and no network code.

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

The emo2 revision favours visible emotion sooner: fewer bootstrap windows, faster smoothing and
one-window clear anger/sadness. After the first 10 windows, expressive windows teach the baseline
less (weight .1) but are never excluded. Neutral evidence (NEUTRAL at least .1 and the model's
strongest answer) returns the mood to neutral. The absolute route lets a strongest happy answer
above .06, or angry above .08, stand in for a rise above the baseline. Inference windows,
scheduling, CPU budget, laughter and the wire protocol are unchanged. See sections 5 and 8 for the
rules, tuning split and before/after streaming measurements.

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

    nix develop <repository> --command cargo build --release --target x86_64-pc-windows-gnu

Shell: rustc 1.101.0. `cpal`, `ort` (rc.13 and rc.15), `tract-onnx` and `rten` each built. A final crate with `cpal`, `rten`,
`rten-tensor`, `earshot`, `rubato`, `realfft`, `hound`, `rtrb` and `serde_json` together also built: one 9.6 MB exe. Its Mac build
listed microphones and loaded the SenseVoice file. No flake change was needed. The Windows exes were not run at the time. They were run on 2026-12-28; see the checklist.

## 5. Emotion to mood

**Moods:** `neutral`, `happy`, `hype`, `angry`, `sad`, `surprised`. Laugh is a separate short signal.

### Features and baseline

Analyse the newest 3 s on the cost schedule in section 3. Pitch uses 40 ms frames, 10 ms hops,
normalised autocorrelation, 70 to 400 Hz, peaks above .5 and levels within 25 dB of the window's
90th percentile. A window needs at least 1.2 s of confirmed speech. Missing pitch cannot become a
mood feature, but unvoiced laughter can still be detected. A window with all its features is
**usable**.

| Feature | Value | Minimum sd |
|---|---|---|
| `loud` | mean level, dBFS | 1 |
| `pitch` | median pitch, semitones | .5 |
| `high` | 90th percentile pitch, semitones | .5 |
| `H S A N U` | `ln(p + .0001)` for happy, sad, angry, neutral, surprised | 1 for H/S/A/U; .5 for N |

`p` is the softmax over all columns of SenseVoice row 1, including unknown, never renormalised
among emotions. Fear, disgust and unknown cause no mood. A probability compared with a floor below
is `p + .0001`.

`z = (value - earlier_mean) / max(earlier_sd, minimum_sd)`, unclamped. The current window never
enters its own baseline. Model mode decides after two earlier usable windows, basic mode after five.
Before that the mood is neutral.

The baseline is a weighted mean and variance (Welford). On **every** usable window the old weight
and sum of squares first decay with a 180 s half-life, counted in confirmed speech, and the window
is then added with weight `w`:

    mean   += w * (x - mean) / (weight + w)
    weight += w

`w` is 1, except in model mode for an **expressive** window after the first ten observations, where
it is .1. A window is expressive when its own, unsmoothed values are not neutral evidence (below)
and either:

- `prosodyArousal` is above 1.5, or
- H, S, A or U is above 1.5 sds with a probability above .04, .10, .03 or .04 respectively.

No window is dropped. A minute of excitement therefore stays visible, while an unusual opening or
an old profile is still unlearnt. The first ten observations are at full weight so that an unusual
first few seconds cannot become the reference.

A saved calibration profile keeps its eight means and eight sds. It loads as five observations with
weight 5, so decisions start at once and five more windows are learnt at full weight. The format and
its validation have not changed. Calibration fitting uses every usable talk window at weight 1.

### Scores

    prosodyArousal = (0.5*loud + pitch + high) / 2.5
    modelArousal   = (max(H, A, U) - max(S, N)) / 2
    arousal        = (prosodyArousal + modelArousal) / 2
    valence        = (H - max(S, A)) / 2

Basic mode uses prosody arousal as `arousal` and zero valence. Rules use unclamped scores; only the
wire value is clamped. Weights are hand-set. There is no fitted classifier.

### Smoothing

Each z-score and each probability is smoothed with `alpha = 1 - exp(-dt / t)`, where `dt` is the
audio time between analysed windows. `t` is .5 s in model mode and 1.5 s in basic mode. The first
value is taken as it is. Everything below uses the smoothed values: H, S, A, N, U are z-scores and
pH, pS, pA, pN, pU are probabilities.

### Model decisions

`s` is `voiceSense`. An answer is **dominant** when its probability is above each of the other four.

**Neutral evidence:** pN is at least .1 and dominant. The mood is neutral at once, except for
the rising happy evidence below. It wins over `voiceHold` and over a running surprise.
`voiceSense` does not move the neutral probability floor.

**Rising happy evidence:** H > 2/s, prosody arousal > 1.5/s, combined arousal > .8/s,
pH >= .02, and pH exceeds pS, pA and pU. If happy or hype is enabled, choose hype when enabled,
otherwise happy. This evidence bypasses neutral cancellation, competing margins and a rival hold.
It targets happy windows spent waiting in neutral, angry or surprised during the tuning trials.
Baseline learning still uses the original neutral-evidence rule.

Otherwise each mood has a condition. `k` is 1 to enter and .5 to stay:

| Mood | Condition | Probability floor | Margin |
|---|---|---|---|
| happy | H > k/s, **or** pH is dominant and above .06 k | pH >= .02 k | H - 1/s, or ln(pH / .06) if pH is dominant and that is larger |
| hype | the happy condition and arousal > .8 k/s | pH >= .02 k | arousal - .8/s, or ln(pH / .06) likewise |
| angry | (A > 1.2 k/s **or** pA is dominant and above .08 k) and arousal > .5 k/s | pA >= .015 k | A - 1.2/s, or ln(pA / .08) if pA is dominant and that is larger |
| sad | S > 1.5 k/s and arousal < -.5 k/s | pS >= .05 k | S - 1.5/s |
| surprised | U > 1.5 k/s | pU >= .02 k | U - 1.5/s |

This absolute route covers speech that the model names clearly while the z-score barely moves, for
example a speaker who sounded much the same in the earlier windows. Sad still requires its
relative rise. An unguarded absolute sad route failed recovery on tuning speakers.

The candidate is the passing mood with the largest positive margin among happy, angry, sad and
surprised. A happy candidate becomes hype when hype is allowed and arousal is above .8/s. A mood that
is switched off is not a candidate, except that happy still leads to hype. Anger and sadness need the
condition on the last analysed window only. Surprise lasts at most 1.5 s, and U must fall to .75/s
or lower before it can happen again. Laugh is separate: row 2 laughter probability above .5.

### Stability and intensity

From neutral, the candidate is taken at once. A surprise or rising happy evidence interrupts a mood. Other moods are
held for `voiceHold`, default 4 s. After the hold, a different candidate replaces the mood if its
margin is more than .4 larger; if not, the mood ends when it fails its condition at `k` = .5. Four
things end a mood during the hold: neutral evidence, 10 s without confirmed speech, moods switched
off, and that mood's own switch. Laughter lasts until the next analysed window plus 1 s. A gap in
the audio clears the window, smoothing, run counts, mood and laugh, and keeps the baseline.

    e(E)       = E / s
    part(x, E) = clamp((x - e(E)/2) / e(E), 0, 1)
    fade       = 1 through 3 s silence, then exp(-(silence - 3)/4), zero from 10 s

| Mood | Level before fade |
|---|---|
| happy | part(H, 1) |
| hype | min(part(H, 1), part(arousal, .8)) |
| angry | part(A, 1.2) |
| sad | part(S, 1.5) |
| surprised | part(U, 1.5) |
| basic hype | part(arousal, 1) |
| neutral | 0 |

In model mode, when pH (for happy or hype) or pA (for angry) is dominant, the level is at least
`clamp(p / floor - .5, 0, 1)` with the floor .06 or .08. For hype this minimum is itself capped at
part(arousal, .8). Then multiply by fade. The level is recomputed on each analysed window, each mood
change, each settings change and once a second.

### Basic mode

Basic is neutral or hype only. Hype requires prosody arousal > 1/s for three consecutive analysed
windows; staying uses half the threshold, with the same hold. It decides after five earlier windows,
learns every window at weight 1, smooths over 1.5 s, has zero valence and no laugh. Its behaviour is
the same as before emo2. Excitement can be anger; prosody cannot reliably tell them apart.

### Evaluation and selection

`tools/voice-eval.sh --grid --cache /private/tmp/atorie-voice-cache --model FILE --assets DIR`
compares settings on derived numbers without running inference again. CREMA-D speakers use a fixed
hash split and ARCTIC tuning speakers are awb, bdl and clb. Settings were chosen on those tuning
speakers only. MELD is reporting only. Report speakers were visible while earlier versions were
chosen, so this is not an untouched benchmark.

The sad task experiments and latest tuning/report figures are in section 8. The following
paragraph records the earlier emo2 selection. Sad retains the task-start rule: the tested changes
that improved recognition failed recovery or calm reading.

The emo2 aim of a median delay of 4 s or less to happy or hype was **not met** on tuning speakers:
4.4 s with 6 of 9 heard. Three further settings were tried. A happy floor of .045 changed nothing
measured. Smoothing over .25 s lost a recovery case. A neutral-evidence floor of .15 heard 8 of 9
with recovery intact, but at 4.6 s; its effect on calm reading was not measured. None was adopted.

**Calibration (optional, about 25 s):** stay quiet 3 s; talk normally 10 s; then hold the five sounds in the section 2 table for 2 s each.
It saves only numbers: noise level, `lo` and `hi`, five vowel templates (each half generic, half theirs), and mean and sd of the features.
A step with too little signal is repeated. A bad result keeps the old profile.

**Streamer controls:** mic, mouth size, noise gate, moods on or off, mood sensitivity, hold time, a switch per mood, calibrate, reset.

## 6. Protocol

All messages are one JSON object per line or frame, under 256 bytes unless noted. Numbers have at most two decimals.

### Starting atorie-voice
- `atorie-voice --list` prints one `mics` line and exits. It opens no stream.
- `atorie-voice --mic default|<id> [--model <file>]` runs until stdin closes.
- `--wav <file> [--fast]` replaces the mic.

Changing the mic restarts the program. Other settings go over stdin, so the baseline is not lost.

### atorie -> atorie-voice (stdin)
| Message | When |
|---|---|
| `{"t":"tune","gate":-50,"mouth":1,"mood":1,"sense":1,"hold":4,"allow":["happy","hype","angry","sad","surprised","laugh"]}` | at start and on change |
| `{"t":"profile","data":{...}}` | at start, if one is saved. Up to 4 KB |
| `{"t":"calibrate","op":"start"}` or `"cancel"` | from the panel |

### atorie-voice -> atorie (stdout)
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

`atorie` drops any line that breaks these ranges, as `tracking.rs` does now, with a larger limit for `profile` and `mics` only.

### atorie -> overlay
- `mouth`, `mood` and `laugh`, unchanged.
- `{"t":"hush"}` when voice stops for any reason: close the mouth, end the laugh, forget the voice mood. Do not reuse `release`, which lets go of held keys.
- The overlay does the same reset **itself** when its socket closes, because no `hush` can arrive then. It also does it on a `state` with `voice` false, in case
  it missed the `hush`. Closing the socket still releases the keys, as today.
- `{"t":"state","kb":false,"mouse":false,"voice":false}`: `voice` is new. Never saved.

### atorie -> panel
`state`, `mood`, `laugh`, `meter`, `calib`, `fault`, `ready`, and:

    {"t":"mics","list":[...],"selected":"default"}
    {"t":"voiceprofile","saved":true}

Mic names can contain a person's name, so `mics` goes to panels only and is never logged. The profile data itself never goes to a page.

### What atorie resends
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
- `atorie` forgets the last `mood`, `laugh` and `ready` when voice stops. It keeps the last `fault`, so the panel can say why it stopped.
- Connecting never starts `atorie-voice`. The panel sends `{"t":"mics"}` when its voice section opens, and only that runs `atorie-voice --list`.
- Two existing tests count the snapshot frames (2 and 3) and must be updated.

### Panel -> atorie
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

**Mouth.** One generated mouth for talking and moods, drawn where the smile is, with the smile's ink weight. Closed, it is
the resting smile (or the sad face's frown); it morphs from there and never swaps to another mesh. It stands in for
`B.m` while voice is on. The upper line keeps a slight smile, the lower line is a rounded bowl, and it is wider than tall.

Shape names are those in the section 2 table. Sizes are multiples of the resting smile's width, ink included, at full
opening and Mouth size 100%.

| Shape | Width | Look |
|---|---|---|
| closed | 1.0 | today's smile |
| aa | 1.4 | the deepest, tongue |
| ih | 1.6 | wide and shallow, teeth |
| ou | 1.05 | small cup |
| ee | 1.6 | the widest, teeth and tongue |
| oh | 1.2 | deep cup, tongue |

- `open` drives the opening and is eased by 20 ms, so m, b and p close. Width and the five weights ease more slowly (about
  75 ms), so vowels flow.
- Moods bend the talking mouth's corners: sad arches both lips, angry arches and squares it and shows gritted teeth, happy and
  hype turn the corners up. After a phrase (0.6 s without sound) a mood shows its own mouth.
- The voice usually sends a mood at `level` .5, so the mouth takes a mood's shape early: fully at .33 for angry, .42 for
  surprised, .63 for hype and .71 for laugh. Angry's corners are down from .25. Surprised is a small round o.
- Only hype and laugh are big: at `level` 1 about 1.7 times the happy mouth, with teeth and tongue. For them the glasses sit
  up to about 8 px higher to keep skin above the mouth.
- Teeth and tongue grow out from under the lips only when the opening has room for them.
- **Mouth size** (`voiceMouth`). `atorie-voice` sends `open` times this setting. The overlay reads the setting from `config`,
  divides it out again (up to 1) and scales the drawing: 0.45 of the added size at 30%, 0.61 at 50%, 1.3 at 200%.
- **Fit.** The face between glasses and collar is short. The mouth slides up to stay above the collar and keeps 3 px of
  skin under the glasses (at 1100x760). While it is in use, head and glasses sit about 3 px higher, steadily, so he does not bob.
  Only when he looks so far down that no readable mouth fits does the head pitch back and lift further.
- A frame (16 ms) changes the mouth by at most about 3 px in width, 7.5 in height and 4 in centre (same size).

| Mood | Face | Body and extras |
|---|---|---|
| happy | cheeks up, eyes curve closed now and then, mouth corners up | soft sway, light blush |
| hype | today's hype, wide eyes, big open smile | today's hop, stronger with `level` |
| angry | brows down and in, lids half down, wide mouth with teeth | leans forward, small shake, puff of steam, cat's ears back |
| sad | today's sad, brows up in the middle | today's cloud, slower breathing |
| surprised | brows high, lids gone, small O mouth | quick jump back, glasses bounce, cat looks at him |
| laugh | eyes shut in arcs, wide open mouth | shoulders bounce about 5 times a second, head back |

- **Brows** are new. The fringe and glasses fill that area, so draw them in front of the hair, cartoon style. Hidden when neutral.
- **Talking motion** is most of the VTuber feel: head nods on loud syllables, slight tilt that changes between phrases, body follows a moment later.
- Scale every mood by `level` (a manual mood counts as 1) and blend over about 250 ms. Typing paws, blinking and glasses keep working in every mood.
- All 9 outfits must be checked: hats and the hoodie can cover brows.

The drawn result is in `docs/reference/` (`mouths.png`, `moods.png`, `moods-by-outfit.png`). The owner should approve it before merge.

## 8. Test plan

`cargo test` uses small committed clips; the larger sets run from a script and are never committed.
**Live speech is untested** until the manager checks the owner on their Windows PC: five tries each
of happy or excited, angry and sad, followed by five minutes of normal talk. Recorded clips do not
prove the owner target of 10/15 correct within 4 s with at least 3/5 for each mood.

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
| Model on acted clips: balanced accuracy | >= .45 | .495 report speakers, bootstrap included |
| Model on acted emotional clips: named coverage / named precision | Coverage >= 33%, a regression floor; target 45%. This branch introduced the gate at 45% for earlier rules, and the manager set it to 33% after the recovery rules lowered coverage. Precision >= 70% | 36.2% / 88.7%. Passes; coverage is below the 45% target |
| Model on acted clips: neutral stays neutral | >= .88 | .980 report speakers |
| Model on conversational clips | balanced accuracy >= .34; report neutral retention honestly | balanced .353, named precision .432, neutral retained .790; `main` .335 / .459 / .827 |
| Basic on acted clips: hype on angry or happy clips | >= 20% | 25.4%, bootstrap included |
| Basic on acted clips: hype on neutral or sad clips | <= 3% | .1% report speakers |
| Basic on conversational clips: hype on neutral clips | <= 10% | 5.2%, bootstrap included |
| Basic: moods other than neutral and hype, any `laugh`, or valence not 0 | none | by design |
| Formulas in section 5, steps 1 to 3 | fixed z-score inputs give hand-worked answers | unit tests `formulas_unclamped`, `sensitivity_divides_thresholds_once` pass |
| `level`, hand-worked | the examples below, to two decimals | unit test `level_examples` passes |
| Socket closes during a mood, an open mouth and a laugh | overlay returns to the voice-off picture without a `hush`; keys released | not measured |
| Snapshot on connect | exactly the frames and order in section 6, for both roles, voice on and off | not measured |
| Mood changes on neutral reading, live, real time, 3 minutes per report speaker | Model mean <= 4 a minute, no speaker above 5. Owner-approved trade-off from the original 2 | Model mean 2.92, max 4.00; basic mean .33. Each speaker has only 74 to 82 s of unique speech looped to 180 s, so later episodes are not independent, and the run resolves .33 a minute |
| Any mood after silence | neutral within 12 s | 10.0 s in both modes, after real speech |
| Emotion thread, live, real time | <= 20% of one core, per instance | **18.3% model, .23% basic**, four instances in real time, arm64 macOS release. Historical M2 Pro run: 19.0% model, .5% basic. Windows, 2026-12-28: 18.6% model and 2 to 5% basic, on a recorded speech file played in real time |
| Live path with a slow model: no drops, no gaps, bounded lag, budget | 0 dropped, 0 gaps, lag < 1 s, <= 20% | Committed test `live_pace_with_a_slow_model_drops_nothing_and_keeps_the_budget` (250 ms classifier, 6 s paced): passes. Paced reading worst lag .390 s; blocks are queued on the worker thread, so the lag is the analysis time in the single-thread test |
| Voice off: screenshots | pixel-identical to baseline | not measured |
| Unusual 5 s opening, then neutral speech, per report speaker | neutral within 30 s, >= 90% neutral in the last minute | 24 of 24, worst 95%, slowest 13.1 s |
| Saved profile that no longer fits, then neutral speech | same | 24 of 24, worst 98%, slowest 8.0 s |

### Sad task, 2026-12-29

The target is not met. Parameters were chosen only on the nine tuning speakers. No further search
used the eight report speakers. Before means the rules at task start, `be0332d`, frozen in
`response::task_before`; the older emo2 comparison below uses `main` instead. All response figures
use sensitivity 1, contiguous 16 ms blocks, the RMS speech proxy, and fixed analysis costs. Each
speaker has one deterministic trial per emotion and cost, not five independent attempts. Audio
latencies omit inference and presentation time. No scheduling, window length or speech minimum changed.

#### What blocks sad on tuning speakers

These are the four analysed windows in the first 4 s, at 200 ms cost. S and arousal are smoothed.
The floor column counts windows with pS < .05; neutral counts immediate cancellations. Several
conditions can block the same window. Ordinals follow stable speaker order within the tuning split.

| Ordinal | Sad onset: S range; arousal range | Floor / neutral blocks | After 60 s sad: S range; arousal range | Floor / neutral blocks |
|---:|---|---|---|---|
| 1 | -.34 to 1.27; .00 to .42 | 4 / 3 | -.24 to 1.73; -.56 to .48 | 3 / 1 |
| 2 | -.87 to 1.97; -.27 to .07 | 2 / 2 | .16 to 1.14; -.46 to -.27 | 0 / 2 |
| 3 | -.11 to 1.40; -.27 to .17 | 0 / 2 | .53 to .93; -.07 to .34 | 0 / 0 |
| 4 | -.08 to 1.10; .23 to .54 | 0 / 1 | .29 to .74; -.17 to .11 | 0 / 0 |
| 5 | -2.02 to .86; -.30 to .62 | 1 / 2 | -.30 to .36; -.62 to .62 | 0 / 0 |
| 6 | -.69 to 1.20; -.31 to .70 | 0 / 1 | .28 to .82; -.15 to .33 | 0 / 0 |
| 7 | .15 to 1.53; -1.84 to -.63 | 0 / 1 | -.85 to .88; -.65 to .01 | 0 / 0 |
| 8 | .44 to 1.69; -.78 to 1.04 | 1 / 3 | .18 to .73; -.21 to 1.08 | 1 / 4 |
| 9 | -.94 to 1.45; -.19 to .20 | 3 / 3 | -.13 to 1.01; -.50 to .29 | 0 / 0 |

Only ordinal 7 reaches sad within 4 s. Ordinals 2, 3 and 9 reach it later, at 4.368, 6.384 and
6.384 s. All other onset trials miss the ten-second interval. At onset, ordinal 2 is blocked by
arousal once S passes; ordinal 8 first passes the relative/arousal pair but neutral cancels it,
then arousal blocks it. The other misses have insufficient S as well as arousal or floor blocks.
After a minute, eight speakers never exceed S=1.5 in those four windows. Ordinal 1 exceeds it only
when arousal fails. The relative contrast against the adaptive baseline is insufficient. These different windows do
not isolate adaptation from clip differences; slowing expressive learning alone did not recover
it safely. Reconstructed unsmoothed scores show no missed four-second trial
where smoothing alone hid an otherwise passing relative/arousal pair without another block.
The consecutive guard already needs just one model window.

Happy tuning windows show another delay: some clear happy windows occur by 3.360 s but neutral
cancellation or an earlier angry/surprised hold defers them. Rising happy evidence addresses that
waiting. It does not shorten the 3 s window or the one-second minimum cadence.

#### Tuning trade-offs

| Setting | Sad onset within 4 s | Sad after minute within 4 s | Recovery | Decision |
|---|---:|---:|---|---|
| Task start | 1/9 | 0/9 | 54/54 | Reference |
| Dominant SAD > .10, no relative/arousal guard | 8/9 | 8/9 | fails, worst neutral tail 30% | Reject |
| Absolute floor .30 alone | 6/9 | 7/9 | fails, worst tail 39% | Reject |
| Floor .30, S > .5, arousal < .5 | 6/9 | 7/9 | fails, worst tail 50% | Reject |
| Floor .30, S > 1, arousal < .5 | 5/9 | 2/9 | 37/54, worst tail 82% | Reject |
| Floor .30, S > 1, arousal < 0 | 4/9 | 2/9 | 37/54, worst tail 85% | Reject |
| Floor .10, S > 1.5, arousal < .5 | 3/9 | 1/9 | 52/54 | Reject |
| Same, expressive learning weight .01 | 3/9 | 2/9 | 51/54 | Reject |
| Floor .10, S > 1.5, arousal < -.25 | 3/9 | 0/9 | 52/54 | Reject |
| Floor .10, S > 1.5, arousal < -.4, happy evidence | 2/9 | 0/9 | 54/54 | Reject: report calm reading >5 changes/min |

The guarded happy change hears tuning happy/hype within 4 s for 8/9, up from 3/9; ten-second hits rise
from 6/9 to 9/9 and median delay falls from 4.376 to 3.360 s. Sustained happy stays 8/9 within 4 s.
Anger stays 9/9 at onset and 8/9 within 4 s after a minute. With sad reverted, tuning sad stays
1/9 within 4 s at onset and 0/9 after a minute. Clip coverage is 44.10%, precision 87.69%, neutral
retention 97.88% and balanced accuracy .5485. Tuning calm reading has unchanged
change rates of 1.33, 2.00 and 1.67 per minute, with zero false sad entries, on awb, bdl and clb.
Three different broader sad ideas failed to produce a safe target setting. Search stopped.
The last sad candidate also raised ksp false sad entries from .67 to 1.67 per minute on the fixed
200 ms clock, and changes from 3.33 to 5.33 per minute, above the existing ceiling of 5. Its sad
changes were reverted in full. Only guarded happy evidence remains; the final run below verifies
that subset.

#### Report speakers, before and after

Each cell contains the number heard within 4 s, then within 10 s. Every row has eight speakers.
Before is the task-start rule. After is the final happy-only change. No previously detected
happy/hype or angry speaker is lost at either deadline or cost, checked by ordinal.

| Cost | Emotion so far | Mood | Before: 4 s; 10 s | After: 4 s; 10 s | Before / after median s |
|---:|---:|---|---|---|---|
| 200 ms | 0 s | happy-or-hype | 3; 8 | 3; 8 | 4.368 / 4.368 |
| 200 ms | 0 s | angry | 7; 7 | 7; 7 | 2.352 / 2.352 |
| 200 ms | 0 s | sad | 1; 4 | 1; 4 | 5.376 / 5.376 |
| 200 ms | 60 s | happy-or-hype | 5; 5 | 5; 5 | 1.792 / 0.000 |
| 200 ms | 60 s | angry | 6; 7 | 6; 7 | 1.808 / 1.808 |
| 200 ms | 60 s | sad | 1; 1 | 1; 1 | 0.000 / 0.000 |
| 500 ms | 0 s | happy-or-hype | 2; 6 | 2; 6 | 4.736 / 4.736 |
| 500 ms | 0 s | angry | 5; 6 | 5; 6 | 2.224 / 2.224 |
| 500 ms | 0 s | sad | 1; 2 | 1; 2 | 3.480 / 3.480 |
| 500 ms | 60 s | happy-or-hype | 6; 6 | 6; 6 | 2.016 / 1.504 |
| 500 ms | 60 s | angry | 4; 5 | 4; 5 | 0.000 / 0.000 |
| 500 ms | 60 s | sad | 1; 1 | 1; 1 | 0.000 / 0.000 |

Sustained happy already present at the boundary rises from 2/8 to 3/8 at normal cost. Its zero
median is retention, not a new onset. Happy onset stays at 3/8 within 4 s, below the required 7/8.
Sustained happy stays 5/8, below 6/8. Sad onset and retention stay 1/8, below 60%.

| Clip metric, report speakers | Before | After |
|---|---:|---:|
| Acted emotional coverage | 36.22% | 36.59% |
| Acted named precision | 88.70% | 88.62% |
| Acted neutral retained | 98.05% | 98.05% |
| Acted balanced accuracy | .4953 | .4976 |
| MELD balanced accuracy | .3531 | .3531 |
| MELD neutral retained | 79.04% | 79.04% |
| MELD named precision | 43.20% | 43.20% |
| Basic hype on acted happy/angry | 25.42% | 25.42% |
| Basic hype on acted neutral/sad | .11% | .11% |
| Basic hype on MELD neutral | 5.20% | 5.20% |

The 45% coverage target remains unmet, so the regression gate stays at 33%. These clip scores use
176 acted and 260 conversational report clips and average ten deterministic orders. Every one of
the 48 report recovery cases passes. Worst final-minute neutral fractions and slowest recovery are
unchanged: fresh happy/angry/sad 95%/95%/98.3% and 13.128/8.088/5.016 s; saved profiles
98.3%/100%/100% and 8.048/8.048/5.024 s.

Paired calm reading at fixed 200 ms cost, three minutes each:

| Speaker | Before / after changes/min | Before / after false sad entries/min |
|---|---|---|
| jmk | 2.33 / 2.33 | .33 / .33 |
| ksp | 3.33 / 3.33 | .67 / .67 |
| rms | 2.00 / 2.00 | 0 / 0 |
| slt | 2.00 / 2.00 | 0 / 0 |
| Mean | 2.42 / 2.42 | .25 / .25 |

False sad means a new entry into sad on labelled neutral speech, not seconds spent sad. Both the
fixed-clock and paced checks enforce at most 4 changes/min on average and 5 for every speaker.
Final paced reading, cache disabled, one isolated release run on arm64 macOS:

| Mode | Speaker | Changes/min | False sad entries/min | Runs | Worst lag |
|---|---|---:|---:|---:|---:|
| Basic | jmk | .67 | 0 | 177 | 11 ms |
| Basic | ksp | .67 | 0 | 177 | 129 ms |
| Basic | rms | 0 | 0 | 177 | 128 ms |
| Basic | slt | 0 | 0 | 177 | 128 ms |
| Model | jmk | 3.00 | .67 | 169 | 222 ms |
| Model | ksp | 4.00 | 1.00 | 169 | 292 ms |
| Model | rms | 2.00 | 0 | 169 | 287 ms |
| Model | slt | 3.33 | .33 | 169 | 286 ms |

Mean changes/min are .33 basic and 3.08 model. CPU share per instance is .42% and 19.09% of one
core respectively, below 20%. Maximum model run cost is 237 ms. Worst lag is below one second.
Paced false sad averages .50 entries/min in model mode. The paired fixed-cost before/after figure
is .25 entries/min; the measured-cost schedule samples different windows, so these are separate
measurements. There was no fresh paced task-start run, and no claim of a CPU improvement.

The final `voice-eval.sh --full` exits 0: rules/model reference, engine integration, corpus,
response, recovery, both calm-reading checks, joined reference, laughter and silence all pass.
The model hash is verified by the script. Laughter stays 22/30, with 0/30 keyboard, mouse and
breathing, 1/30 coughing, and zero speech-clip laughter. Silence returns neutral in 10 s in both
modes. Passing these regression checks does not satisfy the unmet emotion targets above.

#### Built consumer and limits

A temporary 156 s WAV joins the report ordinal 2 neutral/emotion clips in the same stable order:
40 s neutral, 8 s happy, 40 s neutral, 8 s angry, 40 s neutral, 8 s sad, then 12 s silence.
The release `atorie-voice --wav FILE --model FILE` receives the section 6/SPEC start-up tune line,
sensitivity 1 and hold 4, with every mood enabled. No profile is loaded. It runs in real time,
using the real speech gate and measured model cost, without the test cache. The reference uses
`Emotion::process` with the RMS proxy and fixed 200 ms cost.

| Mood | Emotion onset | Reference first mood | Real stdout first mood | Real delay |
|---|---:|---:|---:|---:|
| happy or hype | 40 s | 44.368 s | 44.410 s | 4.410 s |
| angry | 88 s | 89.728 s | 89.910 s | 1.910 s |
| sad | 136 s | 139.120 s | 139.255 s | 3.255 s |

The child emitted real `mood` JSON lines with level 1 for each of these moods. Neutral returned at
154.026 s, compared with reference 154.000 s. Stderr was empty, stdin close exited 0 in .023 s,
and the temporary WAV was deleted. This checks the consumer path, not accuracy on another set of
speakers; even this happy trial misses 4 s. The overlay was not checked in this sandbox.

The final project check passes format, clippy, workspace Rust tests and the Windows cross-build.
The script exits 1 because the Node browser checks have no available Chrome-family browser with
CHROME unset. Those browser checks were not run; the reviewer owns them. One earlier concurrent
debug pacing test failed its wall-clock budget; the subsequent project Rust run passes it.
Live speech on the owner's Windows PC remains untested.

### Historical emo2 before/after, sensitivity 1

Measured 2026-12-29 on arm64 macOS with `tools/voice-eval.sh --full`, with other work running on the
machine. **Before** is the rules on `main`, replayed by the same harness on the same audio and
clock. **After** is section 5. Report speakers only; nothing was tuned on them in the final run.

**Accepted and open.** The manager accepted these figures on 2026-12-29. The next emotion task is
to take them up.

- After one minute of happy speech, happy or hype is still shown for 5 of 8 speakers, below the
  expected 7. `main` is at 2 of 8.
- After one minute of angry speech, angry is still shown for 7 of 8. `main` is at 0 of 8.
- On a slow PC (500 ms a run) these are 6 and 5 of 8.

**Coverage gate.** Acted emotional coverage is 36.2%; `main` is at 25.3%. This branch introduced the
gate at 45% for earlier rules. The manager set it to a regression floor of 33% after the recovery
rules lowered coverage. 45% stays the target and is not met.

| Clip metric | Before | After |
|---|---:|---:|
| Acted emotional coverage | 25.3% | 36.2% |
| Acted named precision | 89.9% | 88.7% |
| Acted neutral retained | 98.3% | 98.0% |
| Acted balanced accuracy | .428 | .495 |
| MELD balanced accuracy | .335 | .353 |
| MELD neutral retained | 82.7% | 79.0% |
| MELD named precision | 45.9% | 43.2% |
| Basic: hype on acted angry or happy | 25.4% | 25.4% |
| Basic: hype on acted neutral or sad | .1% | .1% |
| Basic: hype on MELD neutral | 5.2% | 5.2% |

The report half has 176 acted clips (135 emotional, 41 neutral) and 260 conversational clips. Clip
scores average ten orders and count the windows before the first decision as neutral.

**Streaming response.** 40 s neutral, 8 s of the emotion, 2 s neutral, once per speaker. The second
trial has 68 s of the emotion and scores only its last 10 s. A hit is the matching mood at any point
in those 10 s; happy and hype are one mood. Medians are over hits, in audio time without inference
delay. A mood already showing counts as zero delay.

| Run cost | Emotion so far | Mood | Before: hits; median s | After: hits; median s |
|---:|---:|---|---:|---:|
| 200 ms | 0 s | happy or hype | 5/8; 3.4 | 8/8; 4.4 |
| 200 ms | 0 s | angry | 8/8; 3.4 | 7/8; 2.4 |
| 200 ms | 0 s | sad | 1/8; 4.4 | 4/8; 5.4 |
| 200 ms | 60 s | happy or hype | 2/8; 0 | 5/8; 1.8 |
| 200 ms | 60 s | angry | 0/8; n/a | 7/8; 1.8 |
| 200 ms | 60 s | sad | 0/8; n/a | 1/8; 0 |
| 500 ms | 0 s | happy or hype | 5/8; 4.7 | 6/8; 4.7 |
| 500 ms | 0 s | angry | 8/8; 4.7 | 6/8; 2.2 |
| 500 ms | 0 s | sad | 2/8; 7.2 | 2/8; 3.5 |
| 500 ms | 60 s | happy or hype | 5/8; 2.5 | 6/8; 2.0 |
| 500 ms | 60 s | angry | 1/8; 0 | 5/8; 0 |
| 500 ms | 60 s | sad | 0/8; n/a | 1/8; 0 |

Against `main`, happy is heard for more speakers but later at 200 ms, and anger is heard sooner but
for one speaker fewer (two fewer on a slow PC). Sad stays weak.

**Recovery.** 5 s of an emotion then 175 s neutral, and a saved profile made from that emotion then
180 s neutral. Pass is neutral within 30 s and at least 90% neutral in the last minute.

| Opening | Saved profile | Before: passed; worst neutral; slowest s | After |
|---|---|---:|---:|
| happy | no | 8/8; 100%; 13.1 | 8/8; 95%; 13.1 |
| angry | no | 8/8; 100%; 5.0 | 8/8; 95%; 8.1 |
| sad | no | 8/8; 100%; 5.0 | 8/8; 98%; 5.0 |
| happy | yes | 8/8; 100%; 21.2 | 8/8; 98%; 8.0 |
| angry | yes | 8/8; 100%; 19.1 | 8/8; 100%; 8.0 |
| sad | yes | 8/8; 100%; 5.0 | 8/8; 100%; 5.0 |

`main` passes these too, as it learns every window. The lock-in (sad opening, then ANGRY for most of
the last minute) was in an earlier emo2 version that skipped expressive windows.

**Calm reading**, live, mood changes a minute:

| Mode | jmk | ksp | rms | slt | Mean | CPU/core per instance | Worst lag |
|---|---:|---:|---:|---:|---:|---:|---:|
| Basic, after | .67 | .67 | 0 | 0 | .33 | .23% | 65 ms |
| Model, before (recorded on `main`) | 1.67 | 1.67 | 2.00 | 2.00 | 1.83 | 19.0% | .3 s |
| Model, after | 3.00 | 2.67 | 2.00 | 4.00 | 2.92 | 18.3% | 390 ms |

The model gate is at most 4 mean and 5 for any speaker, and passes. The "before" row was not run
again: it is the second of `main`'s three recorded runs (means 2.17, 1.83, 1.92).

**Other checks.** Silence returns to neutral in 10.0 s in both modes. Laughter is flagged on 22 of
30 laughing clips, 0 of 30 keyboard, mouse and breathing clips and 1 of 30 coughs, and on no speech
clips. Model runs took at most 356 ms, 158 to 160 runs per speaker in three minutes.

`level` examples. Values are after smoothing, and silence is 0 s unless stated:

| Mode, mood | `voiceSense` | Input | Working | `level` |
|---|---|---|---|---|
| model, angry | 1 | A = 1.5 | (1.5 - .6) / 1.2 | .75 |
| same, 5 s of silence | 1 | A = 1.5 | .75 x exp(-2/4) = .75 x .607 | .45 |
| model, angry | 2 | A = .8 | (.8 - .3) / .6 | .83 |
| model, hype | 1 | H = 1.3, arousal = .92 | min((1.3 - .5) / 1, (.92 - .4) / .8) = min(.8, .65) | .65 |
| model, happy, during a hold | 1 | H = .4 | (.4 - .5) / 1 is below 0 | 0 |
| model, happy, dominant | 1 | pH = .072, H = 0 | .072 / .06 - .5 | .70 |
| basic, hype | 1 | prosodyArousal = 1.1 | (1.1 - .5) / 1 | .60 |
| any mood, 10 s of silence | any | any | fade is 0, mood is neutral | 0 |

Also test: output contains only the allowed keys and types; no transcript, file path or mic name on stderr; stdin close ends the program within 500 ms;
`atorie.exe` and `atorie-input.exe` import no audio API; `atorie-voice.exe` imports none of the six input APIs.

**Only a person at the PC can check:** unplugging the mic, changing the default mic, OBS and Discord sharing it, exclusive mode, blocked mic access, CPU
next to a game, lip-sync by eye in a recording, and whether anti-cheat objects.

## 9. Tasks

The finished work lands in this repository as branch `voice`.
The import of the app tree must land first. Then T1; T2 to T6 can run side by side; T7 and T8 last. Paths without a folder are in `app/atorie-voice/`.

| # | Task | Owns | Needs | Proof |
|---|---|---|---|---|
| T1 | Contract. **Stubs** with fixed signatures: `audio`, `mouth`, `emotion`. **Finished code:** program start, engine, calibration, messages. Section 6 goes into the spec | `docs/SPEC.md`, `CLAUDE.md`, `app/Cargo.toml`, `app/Cargo.lock`, `Cargo.toml` with all dependencies, `src/main.rs`, `src/wire.rs`, `src/engine.rs`, `src/calib.rs`. Creates `src/audio/mod.rs`, `src/mouth/mod.rs`, `src/emotion/mod.rs`, then hands them to T2, T3 and T4 | import | Builds for Mac and Windows. A test for every message. Exits when stdin closes. Engine and calibration tests with fake modules, listed below |
| T2 | Capture: mic list, stream, reconnect, resample, WAV input, faults | `app/atorie-voice/src/audio/` | T1 | WAV in at 44.1 and 48 kHz gives the same tone at 16 kHz; fake-device tests for lost, busy and default change; Mac mic runs 10 minutes |
| T3 | Mouth: gate, MFCC, templates, live `lo` and `hi`, fitting a vowel template from given frames | `src/mouth/`, `assets/silero_vad.onnx`, `assets/vowels.json`, `tests/mouth.rs`, `tests/clips/`, `tools/voice-templates.py` | T1 | Mouth rows of section 8, including the four input levels |
| T4 | Emotion: prosody, SenseVoice features and tags, baseline, mood rules, `level` | `src/emotion/`, `tests/emotion.rs` | T1 | Emotion rows of section 8, including the `level` examples; missing and corrupt model both give `basic`; no text decoded |
| T5 | Server: child runner shared with tracking, voice child, routing, config, upgrade | `app/atorie/src/{child,voice,tracking,app,protocol,config,settings,main,export}.rs` | T1 | Existing tests pass; fake child tests as in `tracking.rs`; old `settings.json` keeps its token; voice off at launch; stopping voice does not release keys; export holds no mic id; snapshot matches the section 6 table |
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
- **T8, emotion file:** a separate zip with `sensevoice-small.int8.onnx`, its licence, attribution and checksum, unzipped beside the exe. Atorie never downloads
  anything itself. Tested file, SHA-256: `c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51`.

## Known from the earlier OBS test on Windows
Reported as passed by the project owner's side; not re-run for this plan. It used the app without voice.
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
