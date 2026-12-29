# Spec

## Shape

    atorie-input.exe (only while tracking is on) -> atorie.exe -> ws://127.0.0.1:4747/ws -> overlay/
                                                     |
                                                     /panel: settings, tracking switches, export

`atorie.exe` also serves the pages over HTTP, so OBS needs one Browser Source URL,
`http://127.0.0.1:4747/?stream&token=...`, and one Custom Browser Dock URL,
`http://127.0.0.1:4747/panel?token=...`.

### Why this split
- An OBS Browser Source gives real per-pixel transparency with no window on screen. OBS window capture of a transparent native window is unreliable.
- The panel is a web page so it docks inside OBS and needs no separate window or UI library.
- Input code lives in its own program so that turning tracking off removes it from the machine's running processes.
- An exported HTML file works in OBS with no Atorie program running at all.

## Drawing cost (overlay)

- Messages only change state. Drawing happens once per animation frame.
- In `?stream` mode the overlay draws at most 60 times a second, and 30 after 3 s without a message or a click.
  Motion follows real time at any frame rate: a slow page skips frames and never slows down.
  In the 30 fps state a mood that is moving can be drawn one 16 ms step later than at 60.
- A frame is left out only when the source runs well above the cap and the wait since the last draw stays under
  40 ms. A source at 30 fps or lower is never thinned. Animation steps on every frame, drawn or not.
- Automatic quality, `?stream` only: when animation frames arrive more than 45 ms apart on average for 3 s, it
  steps down, and after a longer run under 36 ms it steps back up. Levels: 0 as designed, 1 shadow map 512,
  2 shadows redrawn at most 4 times a second, 3 shadows frozen until the next config, 4 and 5 picture resolution
  75% and 50%, 6 simple geometry (at most 100,000 triangles), no shadows, resolution 75%. Frames over 100 ms
  apart, or a software renderer, go straight to 6. Each fall to 6 doubles the good run needed to leave it:
  30 s the first time, at most 5 minutes. 10 minutes of good frames at level 0 bring back 30 s. In software it
  never leaves 6.
- `?stats` in the address shows drawn frames a second, the level and the WebGL renderer name on the page.
  Nothing is stored or sent. `buddy.quality()` reports the level; `buddy.quality(n)` sets it for measuring.
- The meshes built in `overlay/index.html` are what gets posed, coloured and measured, but not what gets drawn.
  They are drawn in batches that keep three.js's draw order. Just after load, triangles that no pose can show
  are dropped, a little at a time. A new mesh that moves further than the poses listed in `pruning` needs its
  range added. All shader programs are compiled at load.

## Protocol (app -> overlay, one JSON object per text frame)

| Message | Meaning |
|---|---|
| `{"t":"config","wear":"shu","mood":"auto","slant":11,"show":{"cat":1,"coffee":0,"lamp":0,"table":0,"mouse":1,"kb":1}}` | Send in full on connect, then on every change |
| `{"t":"block","id":4,"down":true}` | A key in that block went down. Send for every new key, even if the block is already held. Drop auto-repeat |
| `{"t":"block","id":4,"down":false}` | Send only when the LAST held key in that block is released (count held keys per block) |
| `{"t":"move","dx":12,"dy":-3}` | Raw mouse counts. Sum them and send at most 60 times a second |
| `{"t":"click","down":true}` | Left mouse button |
| `{"t":"release"}` | Let go of everything. Send when tracking stops, on session lock and on device removal |

- `wear`: shu (goggles, the default), none (just hair), hoodie, beanie, nightcap, headset, aviator, catcap, lantern
- `mood`: auto, sad, hype, sleep
- `slant`: -25 to 25 degrees
- The overlay reconnects by itself and releases all keys when the socket closes.
- FPS games lock the cursor, so only movement is sent, never a screen position. The overlay eases the paw back to the centre between flicks. Sensitivity is the `.0022` in `buddy.move`, multiplied by the `sensitivity` setting.

### Keyboard blocks
Which paw types is decided in the overlay: ids 0, 1, 4, 5, 8 and 9 use the keyboard paw; the others use the mouse paw when the mouse has been still.

| id | Keys (KeyboardEvent.code names) |
|---|---|
| 0 | Escape Backquote Digit1 Digit2 Tab KeyQ KeyW |
| 1 | Digit3 Digit4 Digit5 KeyE KeyR KeyT |
| 2 | Digit6 Digit7 Digit8 KeyY KeyU KeyI |
| 3 | Digit9 Digit0 Minus Equal Backspace KeyO KeyP BracketLeft BracketRight Backslash Delete |
| 4 | CapsLock KeyA KeyS ShiftLeft KeyZ KeyX |
| 5 | KeyD KeyF KeyG KeyC KeyV KeyB |
| 6 | KeyH KeyJ KeyK KeyN KeyM Comma |
| 7 | KeyL Semicolon Quote Enter NumpadEnter Period Slash ShiftRight PageUp PageDown Home End |
| 8 | ControlLeft MetaLeft AltLeft |
| 9 | Space |
| 10 | AltRight MetaRight ContextMenu ControlRight ArrowLeft ArrowRight ArrowUp ArrowDown |

Map from Raw Input scan codes (plus the E0 flag), not virtual keys, so other keyboard layouts still work. Ignore keys that are not in the table.

## Security and privacy
- Any website can try to open a socket to localhost. Require a random token and an exact Origin match, as in `tools/mock-server.mjs`. Keep both checks.
- Create the token on first run and keep it in the app's config, so the OBS URL stays the same.
- Convert key to block id inside the input module. Raw key values must not reach logs, the server or crash reports.
- Even block ids hint at what is typed, so provide a stop hotkey and show clearly whether tracking is on.

## Build order
See `docs/plans/atorie-v1.md`. It also defines the added config fields (`scene`, `ambient`, `sleepAfter`, `sensitivity`, `colors`) and the panel messages.

## Check before relying on these
- **Vanguard (Valorant, League).** Riot blocks the Interception driver. No Riot statement approving a Raw Input listener was found. Finish and test with Minecraft first; the streamer decides about Riot games after asking Riot support.
- **Games run as administrator.** Test whether background Raw Input still arrives. If not, tell the user; do not silently ask for elevation.
- **WebGPU inside OBS.** It arrived on Windows around OBS 33, with reports of missing files in some versions. Before any vgpu port, load a page in a Browser Source that requests an adapter and draws something: `navigator.gpu` existing is not proof. The current overlay uses WebGL and does not depend on this.

## Notes for a vgpu port
Everything on the character is generated in code in `overlay/index.html`; there are no model files.
- Shading: 3-step toon ramp (90, 190, 255 of 255) under one directional light plus ambient.
- Outlines: a second copy of each mesh, back faces only, pushed out along its normals by .045 (.028 for small parts), colour `#1c1733`.
- `loft()` builds hair, tail and hats: a tube with changing width along a curve.
- `tick()` holds all motion: springs, blinking, glasses sliding, falling asleep, the cat.
- Useful first step: split geometry, state and rendering into modules, with the three.js version still passing a visual check.

## Voice protocol (normative)

This section is the single normative voice protocol; the voice plan describes implementation and evaluation.

All messages are one JSON object per line or frame, under 256 UTF-8 bytes unless noted, excluding the line ending. Output numbers have at most two decimals, including saved calibration profiles. Reject unknown fields, unknown enum values, non-finite numbers, wrong types and out-of-range values. Do not clamp invalid incoming commands.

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
| `{"t":"mouth","open":0.62,"v":[0.7,0.1,0,0.2,0]}` | `open` 0..1; `v` is aa, ih, ou, ee, oh, each 0..1, sum 1. A closed mouth is `open` 0, whatever `v` says | on change, at most every 32 ms. Opening and closing are sent at once |
| `{"t":"mood","mood":"happy","level":0.7,"arousal":0.4,"valence":0.6}` | `level` 0..1; others clamped to -1..1. In `basic`, `mood` is only `neutral` or `hype` and `valence` is 0 | on change, and every 1 s while not neutral |
| `{"t":"laugh","on":true}` | never sent in `basic` | on change |
| `{"t":"meter","db":-31,"noise":-62,"speech":true}` | -90..0 | 10 a second |
| `{"t":"calib","step":"quiet","left":2.1,"ok":true}` | `quiet` `talk` `aa` `ih` `ou` `ee` `oh` `done` `failed` | 5 a second while calibrating |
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

### Voice privacy and lifecycle

- Microphone code exists only in `app/atorie-voice`. The server starts capture and inference only after an explicit voice-on request. An explicit panel mic-list request may run the short-lived `--list` child without opening a stream. Voice is off at every launch. Off means the voice process is not running, including capture, inference and reconnect workers.
- The child has no network code, downloads nothing and writes no files. Never store, log or send raw audio, transcripts, phoneme sequences, model text, file paths or mic names to logs, telemetry, crash reports or any remote destination. In-memory audio windows are temporary. `--wav` reads a user-supplied local file; it never records a microphone to disk.
- Only the derived values in this protocol may leave the child. `mics` is the explicit local metadata exception: identifiers and names may reach the parent and panel only, without logging. The selected mic id may be saved locally in Settings. Never send it to overlays, presets or exports.
- A calibration profile contains only the numeric schema below and may be saved locally in Settings. Never send profile data to a page. It may not contain audio, strings, paths or identifiers.
- SenseVoice reads only output rows 1 (emotion) and 2 (event). Never decode other rows or ship a token table.
- Closing stdin ends the child within 500 ms, even if capture, inference or stdout is blocked. Changing the mic restarts the child. Tune and profile commands apply without restarting it.
- Source faults `lost`, `busy`, `denied` and `no_mic` immediately close the mouth, send neutral mood and, in model mode, end the laugh. These faults may arrive before the first stream opens and must not stop the child; capture may retry and later emit `ready` on opening. They cancel in-progress calibration while preserving its saved profile. Ignore queued pre-loss emotion results and further blocks until a new stream opens; they must not restore stale voice state, including after reconnect. `silent`, `model_bad` and `none` do not mark a source loss. Audio need not synthesize silence during an outage.
- WAV EOF first drains the emotion results for accepted blocks, including deferred results under `--fast`, then closes the mouth, sends neutral mood and ends any model-mode laugh. Later polls cannot restore the ended state. This resets voice output without stopping the child or releasing held input keys.
- `--fast` removes WAV pacing and retains every emotion block in source order. Live capture bounds the emotion backlog to 256 blocks; a larger inference stall may drop blocks, whose sample offsets expose the gap. Fast replay sends mouth, meter and calibration progress as it reads blocks, then emits derived emotion results in source order after WAV EOF. It waits for module initialization before opening the source, so the complete stdout order is independent of worker scheduling. All elapsed times and rate limits use 16 kHz sample counts, never a wall clock. One block has 256 mono f32 samples (16 ms).

### Calibration profile v1

The `data` object in both profile directions has exactly these fields. All arrays have fixed lengths and every value is finite.

```json
{"version":1,"mouth":{"noise":-70,"lo":-42,"hi":-20,"vowels":[[0,0,0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0,0,0]],"sd":[1,1,1,1,1,1,1,1,1,1,1,1]},"emotion":{"mean":[0,0,0,0,0,0,0,0],"sd":[1,1,1,1,1,1,1,1]}}
```

- `version` is the integer 1. `noise`, `lo`, `hi` are -90..0 dBFS, with `hi - lo >= 12`. Validation allows 0.00001 dB of binary float rounding error at this boundary; a two-decimal interval of 11.99 dB is invalid.
- `vowels` has five 12-MFCC templates, already blended half generic and half personal, in aa, ih, ou, ee, oh order. Values are -10000..10000. Mouth `sd` is a shared 12-value scale, each 0.000001..10000.
- Emotion `mean` and `sd` each have eight values in loud, pitch, high, H, S, A, N, U order. Means are -10000..10000, sds are 0..10000. The algorithm applies its feature-specific floors, including when sd is zero: 1 for loud, H, S, A and U; .5 for pitch, high and N. Basic mode uses only the first three entries.
- The entire profile message is at most 4096 bytes. Invalid or unknown-version profiles never replace a saved profile. Calibration rounds numbers before installing the result, so saving and loading that result is unchanged. A rounded result that fails validation preserves the old profile.

Calibration runs quiet for 3 s, talk for 10 s, then aa, ih, ou, ee, oh for 2 s each. Show the words father, see, food, bed, go for the vowels. Durations round up to whole blocks. Quiet accepts at most 10% confirmed speech; talk and each vowel require at least 50% confirmed speech. A weak step repeats with `ok:false`; three consecutive weak attempts fail. Module fitting may also fail. Cancel, failure and stale results after restart preserve the old profile. Only a fully validated result replaces it, followed by `done` and one `profile` message. Cancel sends no profile or terminal step. Starting again replaces an in-progress calibration.

The writer compares rounded transient values. Mouth weights use largest-remainder rounding to sum to exactly 1; a receiver allows a sum error of at most .011 for floating-point and external senders. Mouth edges and calibration step transitions bypass their periodic caps. Repeated stream opens each send `ready`, and each successful calibration sends `profile`, even if identical to the previous result. Tune `allow` contains at most six distinct entries; it is the list of enabled Config voiceAllow keys. Tune `mood` is the integer 0 or 1. In the child, calibrate accepts only start/cancel; reset is handled by the parent by clearing Settings and restarting voice if it was on.

Meter and calibration cadence uses fixed sample deadlines, 1600 and 3200 samples apart respectively. Send on the first block at or after each deadline, less than 16 ms late during continuous input. Advance from the scheduled deadline rather than the delayed send time, so block rounding does not accumulate drift. Skip missed ticks instead of sending a catch-up burst. Mouth's 32 ms cap still uses actual send times, with opening and closing sent immediately.
