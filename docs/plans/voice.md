# Voice and emotion engine: plan

Date: 2026-12-28. Status: proposal, no product code written.
Paths are as in `mope`. "Measured" means run for this plan on an M2 Pro Mac. Nothing here has run on Windows.

## Answer

One Rust program, `app/mope-voice`, with no DLL and no network code.

| Point | Choice |
|---|---|
| Capture | `cpal` 0.18.2, WASAPI shared mode, our own reconnect logic, `rubato` to 16 kHz mono |
| Mouth gate | Earshot opens the mouth quickly, Silero confirms or closes it |
| Mouth shape | 12 MFCCs against five vowel templates built from CMU ARCTIC. Calibration optional |
| Emotion | Voice prosody blended with SenseVoiceSmall int8, both measured against the speaker's own baseline |
| No model file | Prosody only: neutral, hype and surprised. No angry or sad guesses |
| Model runtime | `rten` 0.28, pure Rust, built into the exe |

**What to expect.** The mouth can look good. Mood will be right for obvious emotion and often wrong for
ordinary talk. In our test the model rule picked the exact emotion in 86% of its calls on acted speech, but
only 34% on conversational TV speech. So it must change mood rarely, fall back to neutral, and lose to a manual mood.

**Owner decisions: none block the work.** No money, account or non-commercial licence is needed.
Two costs to know about: the optional voice pack is a 239 MB file, and it uses about 325 MB of RAM while voice is on.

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

- Isolated synthetic words scored far higher (.73 and .93). Do not quote those: real speech is about .65 to .70.
- That is enough for a cartoon mouth, because loudness drives how far it opens and shapes blend smoothly.
- Calibration mostly rescues voices the generic templates fit badly, so offer it but do not require it.
- Build the templates from CMU ARCTIC, whose licence allows any use with attribution. Not from macOS `say` voices,
  whose licence we have not cleared for shipping.

Method: 512-sample window, 16 ms hop, pre-emphasis .97, 26 mel bands 80 to 7600 Hz, coefficients 1 to 12, distance
scaled per coefficient, softmax to five weights, smoothed over 40 ms. `open` is loudness between the speaker's own
quiet and loud levels. Closed is `open` = 0, which also covers m, b and p.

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
trained classifier. The simpler untrained rule in section 5 scored .69 (acted) and .42 (conversational). AUC .50 is a coin flip.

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
SenseVoice through `rten`, 3 s window: 180 ms on one thread, 108 ms on two, peak memory 325 MB. Once a second is about
18% of one M2 core. **Windows CPU cost is unverified.** Protect the game regardless:
- one below-normal-priority thread, only when the last 3 s holds at least 1.2 s of speech
- if a run takes over 200 ms, wait longer between runs, so it never uses more than 20% of one core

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
listed microphones and loaded the SenseVoice file. No flake change was needed. The Windows exes were not run.

## 5. Emotion to mood

**Moods:** `neutral`, `happy`, `hype`, `angry`, `sad`, `surprised`. Laugh is a separate short signal on top of the mood.

**Inputs, once per second:**
- Prosody z-scores (loudness, median pitch, 90th percentile pitch, pitch spread, brightness).
- Model z-scores: `(log p - running mean) / max(running sd, .5)` for each of the five emotions.
- Running mean and sd use speech only, half-life 3 minutes, and need 5 windows before any mood is reported.
- `arousal` is the mean of the prosody and model arousal. `valence` is happy minus the larger of angry and sad. Both clamp to -1..1.

| Mood | Condition (z-scores) | Extra guard |
|---|---|---|
| hype | happy > 1 and arousal z > 1.2 | |
| happy | happy > 1 | |
| angry | angry > 1.2 and arousal z > .5 | two windows in a row |
| sad | sad > 1.5 and arousal z < -.5 | two windows in a row |
| surprised | surprised > 1.5, or loudness and pitch both jump by 2 | at most 1.5 s, then return |
| laugh | laughter probability > .5 | ends after 1 s without it |

Angry and sad are stricter because a wrong one is the more embarrassing mistake. A threshold of 1 is what the 86% / 34% results used;
**the other thresholds are starting points, not measured.**

**Stability:**
- Smooth scores over 1.5 s. Enter at the threshold, leave at half of it.
- Hold a mood for at least `voiceHold` (4 s). A rival must win by .4. Laugh and surprised may interrupt.
- After 3 s of silence the strength fades with a 4 s time constant; neutral at about 10 s.

**Calibration (optional, about 25 s):** stay quiet 3 s; talk normally 10 s; hold "ah", "ee", "oo", "eh", "oh" for 2 s each.
It saves only numbers: noise level, speech level range, vowel templates, and mean and sd of the features.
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
| `{"t":"mouth","open":0.62,"v":[0.7,0.1,0,0.2,0]}` | `open` 0..1; `v` is aa, ih, ou, ee, oh, each 0..1, sum 1 | on change, at most every 32 ms. Opening and closing are sent at once |
| `{"t":"mood","mood":"happy","level":0.7,"arousal":0.4,"valence":0.6}` | `level` 0..1; others -1..1 | on change, and every 1 s while not neutral |
| `{"t":"laugh","on":true}` | | on change |
| `{"t":"meter","db":-31,"noise":-62,"speech":true}` | -90..0 | 10 a second |
| `{"t":"calib","step":"quiet","left":2.1,"ok":true}` | `quiet` `talk` `aa` `ee` `ou` `eh` `oh` `done` `failed` | 5 a second while calibrating |
| `{"t":"profile","data":{...}}` | numbers only, up to 4 KB | after calibration |
| `{"t":"fault","code":"lost"}` | `none` `no_mic` `lost` `busy` `denied` `silent` `model_bad` | on change |
| `{"t":"mics","list":[{"id":"...","name":"...","default":true}]}` | up to 32 items, 16 KB | `--list` only |

`mope` drops any line that breaks these ranges, as `tracking.rs` does now, with a larger limit for `profile` and `mics` only.

### mope -> overlay
- `mouth`, `mood` and `laugh`, unchanged.
- `{"t":"hush"}` when voice stops for any reason: close the mouth, forget the voice mood. Do not reuse `release`, which lets go of held keys.
- `{"t":"state","kb":false,"mouse":false,"voice":false}`: `voice` is new. Never saved.

### mope -> panel
`state`, `mood`, `laugh`, `meter`, `calib`, `fault`, `ready`, and:

    {"t":"mics","list":[...],"selected":"default"}
    {"t":"voiceprofile","saved":true}

Mic names can contain a person's name, so `mics` goes to panels only and is never logged. The profile data itself never goes to a page.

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

| Shape | Width | Height | Look |
|---|---|---|---|
| closed | - | - | today's smile |
| aa | 1.0 | 1.2 | tall oval, tongue |
| ih | 1.2 | .5 | wide, teeth |
| ou | .5 | .6 | small round |
| ee | 1.25 | .75 | wide, teeth and tongue |
| oh | .75 | 1.0 | round |

Sizes multiply today's open mouth (.095 x .1), then scale by `open`. Blend with the five weights: open in 40 ms, close in 90 ms.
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
- Scale every mood by `level` and blend over about 250 ms. Typing paws, blinking and glasses keep working in every mood.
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
| Vowel frames with the mouth open | >= .95 | .99 |
| Keyboard and mouse: mouth open | <= 2% of time | 0% |
| Breath: mouth open | <= 6% | 3% |
| Onset, analysis only | median <= 45 ms, p90 <= 80 ms | 32, 68 |
| Laughter clips flagged | >= 70% | 80% |
| Laughter on speech clips | <= 2% | 0 to 0.4% |
| Acted emotion, running baseline, balanced accuracy | >= .60 | .69 |
| Conversational emotion | report it, do not gate on it | .42 |
| Mood changes on 10 minutes of neutral reading | <= 2 a minute | not measured |
| Any mood after silence | neutral within 12 s | not measured |
| Emotion thread | <= 20% of one core | 18% on M2 |
| Voice off: screenshots | pixel-identical to baseline | not measured |

Also test: output contains only the allowed keys and types; no transcript, file path or mic name on stderr; stdin close ends the program within 500 ms;
`mope.exe` and `mope-input.exe` import no audio API; `mope-voice.exe` imports none of the six input APIs.

**Only a person at the PC can check:** unplugging the mic, changing the default mic, OBS and Discord sharing it, exclusive mode, blocked mic access, CPU
next to a game, lip-sync by eye in a recording, and whether anti-cheat objects.

## 9. Tasks

Import of the `mope` tree must land first. Then T1; T2 to T6 can run side by side; T7 and T8 last.

| # | Task | Owns | Needs | Proof |
|---|---|---|---|---|
| T1 | Contract: write section 6 into the spec. New crate with argument parsing, stdin/stdout, message types, and empty `mouth` and `emotion` modules with fixed signatures | `docs/SPEC.md`, `CLAUDE.md`, `app/Cargo.toml`, `app/Cargo.lock`, `app/mope-voice/{Cargo.toml,src/main.rs,src/wire.rs,src/mouth/mod.rs,src/emotion/mod.rs}` with all dependencies declared | import | Builds for Mac and Windows; a test for every message; exits when stdin closes |
| T2 | Capture: mic list, stream, reconnect, resample, WAV input, faults | `app/mope-voice/src/audio/` | T1 | WAV in at 44.1 and 48 kHz gives the same tone at 16 kHz; fake-device tests for lost, busy and default change; Mac mic runs 10 minutes |
| T3 | Mouth: gate, MFCC, templates, calibration of vowels | `src/mouth/`, `assets/silero_vad.onnx`, `assets/vowels.json`, `tests/mouth.rs`, `tests/clips/`, `tools/voice-templates.py` | T1 | Mouth rows of section 8 |
| T4 | Emotion: prosody, SenseVoice features and tags, baseline, mood rules | `src/emotion/`, `tests/emotion.rs` | T1 | Emotion rows of section 8; missing and corrupt model both give `basic`; no text decoded |
| T5 | Server: child runner shared with tracking, voice child, routing, config, upgrade | `app/mope/src/{child,voice,tracking,app,protocol,config,settings,main,export}.rs` | T1 | Existing tests pass; fake child tests as in `tracking.rs`; old `settings.json` keeps its token; voice off at launch; stopping voice does not release keys; export holds no mic id |
| T6 | Character: mouth, brows, moods, talking motion, mood order | `overlay/index.html`, `overlay/options.js` | T1 | `tools/shots.mjs`: voice-off shots identical; sheet of 6 moods x 6 mouths x 9 outfits for owner approval; `hush` returns to baseline |
| T7 | Panel and mock: voice section, meter, calibration, fake voice | `overlay/panel.html`, `tools/mock-server.mjs` | T5, T6 | Works at 300 px; switch shows server state; every fault has a plain message |
| T8 | Evaluate, package, Windows check | `tools/voice-eval.*`, `README.md`, `licences/`, voice pack | all | Section 8 table filled in; person's checklist done on Windows |

Notes for whoever does them:
- **T3 before T4 if only one agent is free.** The mouth is the larger visible win, and it works without the model.
- **T4 needs the feature recipe:** 80 mel bins, 25 / 10 ms, Hamming, no dither, samples at 16-bit scale, stack 7 frames every 6, then the mean and scale in
  the ONNX metadata; inputs `language` 0 and `text_norm` 15. Compare with a saved reference: a wrong recipe still gives plausible answers.
- **T5:** `tracking.rs` runs one child and its `finish` resets the whole state. Voice needs its own child and its own state.
- **T8, voice pack:** a separate zip with `sensevoice-small.int8.onnx`, its licence, attribution and checksum, unzipped beside the exe. Mope never downloads
  anything itself. Tested file, SHA-256: `c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51`.

## Unverified
- Anything on Windows: capture, `rten` speed on x86, memory, mic permission errors, anti-cheat.
- Lip-sync delay through OBS. If OBS delays the mic, the mouth may lead the sound; a delay setting could be added later.
- Emotion on real streamer speech, in any language but English, or over a long session. Samples were small: 738 and 531 clips.
- Thresholds in section 5 other than 1.0, and the look of everything in section 7.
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
