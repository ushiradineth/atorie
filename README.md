# Atorie

Atorie (アトリエ, workshop) puts Shu, a cartoon character, on your live stream. Shu sits in your OBS scene as a
see-through overlay, and you change him from a panel inside OBS. He can:

- copy your keyboard and mouse while you play, if you turn tracking on,
- open and close his mouth when you talk, if you turn voice on,
- change his mood from your voice, if you add the optional emotion file.

Atorie is for Windows and OBS. The games it was built around are Minecraft, Valorant and League of Legends,
but read "Games and anti-cheat" below before you use it in a Riot game.

Formerly Mope: the first start copies your settings from `%APPDATA%\mope` and leaves that folder as it was, so the old version still works.

The voice design is described in [docs/plans/voice.md](docs/plans/voice.md).

## For streamers

### What you get

`atorie-windows.zip` holds three programs and a short guide:

| File | What it does |
|---|---|
| `atorie.exe` | The server. Shows the character, the panel and the export. Keep it running while you stream. |
| `atorie-input.exe` | Keyboard and mouse tracking. Runs only while a tracking switch is on. |
| `atorie-voice.exe` | Microphone and mouth. Runs only while Voice is on. |
| `README.txt` | The short OBS guide. Read it first. |
| `licences/` | Licences and attributions for everything inside. |

### Quick start in OBS

1. Unzip the folder anywhere, for example Documents. Double-click `atorie.exe`.
2. A black window opens and prints two lines. Keep it open. Closing it stops Atorie.
3. **Overlay.** In OBS, add a Browser source. Paste the address from the `Overlay (OBS Browser Source):` line.
   Set the width to 1920 and the height to 1080. Leave the custom CSS empty.
4. **Panel.** In OBS, go to View > Docks > Custom Browser Docks, name it Atorie, and paste the address from the
   `Panel (OBS Custom Browser Dock):` line. The panel works at a narrow width.
5. Use the panel to change his outfit, mood, scene, colours and props.

Two panel buttons help here. **Copy OBS URL** copies the overlay address, so you can paste it into OBS
yourself. **Export file** saves one HTML file. Add it in OBS as a Browser source and tick **Local file**. The
export runs with Atorie closed. It has no voice and no keyboard or mouse.

If Atorie says port 4747 is in use, another program has it. Close that program, or start Atorie from a command
prompt with `atorie.exe --port 4748` and use the addresses it prints.

### Keyboard and mouse tracking

Tracking is off every time Atorie starts. Turn on **Keyboard** or **Mouse** in the panel's Tracking section to
start `atorie-input.exe`. Turning both off stops it. The stop shortcut is **Ctrl+Alt+F9**. If another program
already uses that shortcut, the panel says so.

Only which key group is pressed leaves the tracking program, as one of a fixed set of block numbers. Atorie
never records or sends the keys themselves.

### If he lags in OBS

Do these in order:

1. In OBS, go to Settings > Advanced and tick **Enable Browser Source Hardware Acceleration**. Restart OBS.
   Without it your processor draws him, which is many times slower.
2. In the Browser source's properties, make the width and height no bigger than you need. Leave the source at
   60 fps, or set it to 30 fps. Do not go below 30.
3. Cap your game's frame rate, for example at your monitor's refresh rate. A game with no cap can take the
   whole graphics card and leave nothing for OBS.

He also helps himself. In OBS he draws at most 60 times a second, and 30 when nothing is happening. If frames
keep arriving late, he lowers his own quality in steps: softer shadow detail first, then fewer shadow updates,
then a lower picture resolution. When frames are very late, or your processor is drawing him, he goes straight
to a simple look: rounder parts have flat sides you can see, and there are no shadows. He climbs back slowly
when there is room again. Each time he has to go simple again he waits twice as long before trying, up to five
minutes. Ten good minutes at the full look reset the wait. Without a graphics card he stays simple until the
source is reloaded. While he is drawing at 30, a mood that is moving can show one 16 ms step later. His movements
stay on time: on a slow PC he skips frames and never plays in slow motion. A source set below about 22 fps looks
the same to him as a slow PC, so it lowers his quality.

To see what your setup manages, add `&stats` to the end of the address in the Browser source. The top left
corner then shows frames a second, the quality level (0 is the full look, 6 is the simple one) and the graphics
renderer. A renderer named SwiftShader or Basic Render means your processor is drawing him. Nothing is stored or
sent. Remove `&stats` before you go live.

These fixes are measured on a Mac. They are not yet tested on Windows with OBS beside a game.

### Voice setup and calibration

1. In the panel, open **Voice**, turn it on, and choose your microphone with **Microphone**. Use
   **Refresh microphones** if yours is missing.
2. Speak. The **Level** meter should move. If the mouth stays shut, raise the level of your microphone in
   Windows, or lower **Noise gate**. Quieter than the gate, the mouth stays shut.
3. Use headphones if you can. Speakers can open his mouth too, because the program cannot tell your voice
   from the game.
4. **Calibration** is optional and takes about 25 seconds. Stay silent for 3 seconds. Talk normally for 10
   seconds. Then hold each vowel sound for its whole 2 seconds. The panel names the word: hold the vowel in
   *father*, *see*, *food*, *bed* and *go*. A quick word fails the step, and that step repeats. Press **Start**
   to begin, **Cancel** to stop, and **Reset calibration** to go back to the standard setting.
5. Windows must allow desktop apps to use the microphone (Settings > Privacy & security > Microphone).

Voice is off every time Atorie starts. Turning it off stops `atorie-voice.exe`, so nothing is listening.

### Mood from voice (optional emotion file)

Mouth movement works without anything else. Mood from voice needs one more file, the emotion model.
Atorie does not download it for you.

1. Download `model.int8.onnx` (about 239 MB) from
   https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main/model.int8.onnx
2. Check it. Its SHA-256 must be `c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51`.
   In PowerShell: `Get-FileHash .\model.int8.onnx -Algorithm SHA256`
3. Rename it to `sensevoice-small.int8.onnx` and put it next to `atorie-voice.exe`. In the zip, that is the
   same folder as `atorie.exe`. Then turn Voice off and on in the panel.

Without the file, voice still moves his mouth. His mood changes only between calm and excited. Memory and CPU
depend on the file. On Windows 11, with the file, the voice program peaks at about 509 MB of memory and uses
about 19% of one CPU core while voice is on. Without it, it peaks at 16 to 21 MB and uses 2 to 5% of one core.
These were measured on a recorded speech file played in real time, so your PC may differ.

### Tuning

All of these are in the panel and apply at once:

| Setting | What it does |
|---|---|
| Mouth size | How far the mouth opens for loud speech. |
| Noise gate | Quieter than this, the mouth stays shut. |
| Voice sets mood | Off keeps his mood under your manual control. |
| Sensitivity | How easily voice changes his mood. Higher means more changes. |
| Hold | How long a mood stays before another can replace it, from 1 to 20 seconds. |
| Moods from voice | Turn happy, hype, angry, sad, surprised and laughter on or off one by one. |

### How accurate the mood is

<!-- accuracy: begin. Numbers from docs/plans/voice.md section 5, "What these rules score", on held-back speakers. The owner updates this paragraph. -->
**Read this before you rely on mood.** The mood rules were tuned to be calm. They mostly stay neutral, and they react only to clear, strong emotion. The numbers below are on held-back speakers. They are optimistic, because those speakers were visible while the rules were tuned.

- **Acted speech** (CREMA-D, actors): the rules named an emotion in 22% of clips, and it was right 90% of the time when they did. Neutral stayed neutral 98% of the time. Balanced accuracy .45 (chance .25).
- **TV dialogue** (MELD), closer to ordinary talk: they named an emotion in 29% of clips, and it was right 46% of the time. Neutral stayed neutral 81% of the time. Balanced accuracy .34 (chance .20).
- **Laughter:** caught 22 of 30 laughing clips, with no false laughs on speech clips.
- **Calm reading:** at most 2 mood changes a minute.
- **Language:** English only.

So treat mood from voice as a hint for obvious, strong emotion, not as a reading of anyone's feelings. The mouth is a separate matter: it follows loudness and vowel shape, and these numbers do not measure it.
<!-- accuracy: end -->

### Privacy

- Atorie does not record, store, log or send audio, speech, transcripts or key presses.
- Only numbers leave the voice program: how open the mouth is, the mood and how strong it is, and the level.
- Mic names are shown only in the panel. They are never sent to the overlay or to exports.
- Settings are kept in `%APPDATA%\atorie`: your token, presets, mic choice and the calibration numbers.
  Calibration stores numbers only.
- The server listens on this PC only (127.0.0.1), and it checks a token and the page's origin on every
  connection.
- The overlay page loads one font from Google Fonts when OBS shows it. The exported file does not.

### Games and anti-cheat

Riot Games (Valorant, League of Legends) run the Vanguard anti-cheat. Riot publishes no list of approved
programs, and no statement approving a keyboard and mouse listener like Atorie's was found. So no mode of Atorie
is guaranteed in those games. For Valorant and League, use the **exported file** with Atorie closed. Never write
or say that Atorie is "Vanguard safe". Test tracking with Minecraft first. Any Riot game is the streamer's own
decision, after asking Riot support.

Games that run as administrator may not send their input to Atorie. Atorie does not ask for administrator rights,
so in that case tracking simply sees nothing from that game.

### Limits

- Mouth: it follows loudness and vowel shape. Typing and mouse clicks mostly leave it shut. Game sound from
  speakers can open it, so headphones are the real fix.
- Mood: see the accuracy paragraph above.
- Timing: estimated from the Mac tests, the mouth moves about 40 ms after the sound at the median, and about
  80 ms at the 90th percentile. OBS may add its own delay, so the mouth can lead or trail the voice in the
  stream. A delay setting may come later.
- The voice checks for Windows are listed in [docs/windows-checklist.md](docs/windows-checklist.md).

## Status

Tested on Windows 11 with OBS 33.0.3, on 2026-12-28. The full list, with each result, is in
[docs/windows-checklist.md](docs/windows-checklist.md).

The app has been renamed since then, and these results were measured before that. The renamed programs, and the
copy of your old settings on the first start, are **untested on Windows**. That is the first step in the
checklist.

**Passed:**

- In OBS, the overlay is see-through, and a source behind it shows through. Scene and colour changes from the panel
  show at once, and the Browser source connects.
- The exported file shows as a Local File source with Atorie closed, and it has no outside links or Google Fonts.
- Tracking: the keyboard-only and mouse-only switches each ignore the other input. Turning both off stops the
  input program. Ctrl+Alt+F9 stops tracking, and killing `atorie.exe` leaves no input program running. When another
  program holds Ctrl+Alt+F9, the panel reports it.
- The input program follows real keys and mouse movement: letters reach the block ids, and the mouse moves show.
- The zip's files match the build, and the three programs have the expected SHA-256.
- The voice program lists microphones and exits. A recorded speech file opens the mouth in every phrase and
  closes it in every pause. With the emotion file, the model loads with no fault.
- The voice program exits 4 to 20 ms after its input closes. Voice off stops it in about 43 ms, and no copy is left
  running.
- Memory and CPU are in [Mood from voice](#mood-from-voice-optional-emotion-file).

**Partly:** the real microphone was found and opened, but voice reported `silent`. Windows' own meter also read
zero while other programs had the microphone open. The microphone was most likely muted on the device. So live
speech through a real microphone is still untested.

**Still open:**

- Live speech through the real microphone. This comes first.
- The panel as an OBS dock, the **Copy OBS URL** button inside OBS, and an OBS restart.
- Mood: the emotion file in the panel, and a test with a clearly happy or angry voice.
- Killing `atorie.exe` with voice on, and the order of what the panel receives on connect.
- Unplugging the microphone, changing the default microphone, OBS and Discord sharing it, exclusive mode, and
  blocked microphone access.
- CPU next to a game, lip sync by eye, and anti-cheat.
- Keyboard and mouse tracking in Notepad and Minecraft, session lock, device removal, and a game run as administrator.

## Development

### Layout

| Path | What it is |
|---|---|
| `overlay/` | The character page (three.js r128, vendored). `?stream` is OBS mode. |
| `overlay/panel.html` | The settings panel. |
| `app/atorie` | The server, settings, export. It contains no input code. |
| `app/atorie-input` | Keyboard and mouse listener. The only place input code may exist. |
| `app/atorie-voice` | Microphone, mouth and emotion. The only place microphone code may exist. |
| `tools/` | The mock server, screenshot tool and voice templates script. |
| `tests/` | JavaScript tests: overlay, panel, character and the end-to-end test. |
| `scripts/` | `check.sh` (everything) and `package.sh` (the Windows download). |
| `docs/` | The spec, the plans and how the character should look. |
| `licences/` | Attributions and licence texts shipped in the zip. |

### Commands

Enter the development shell with `nix develop`. It sets up Rust with the Windows target, Node, and a
Chromium headless browser (`CHROME`).

- Run the server: `cd app && cargo run -p atorie`.
- Work on the overlay with a stand-in for the server: `node tools/mock-server.mjs`, then open the printed URL.
- Full check: `nix develop -c ./scripts/check.sh`. It runs formatting, Rust tests and clippy, the Windows
  cross-build and the JavaScript tests, including the end-to-end test.
- End-to-end test alone: `nix develop -c node --test tests/end-to-end.test.mjs`. It builds `atorie` and
  `atorie-voice`, feeds `atorie-voice` a WAV through a test-only wrapper, drives the real overlay in Chrome, and
  checks that the mouth opens in speech, closes in silence and hushes when voice is switched off. It uses a
  temporary settings folder and a free port, and it checks that nothing is left running. It never opens a
  microphone.
- Windows download: `nix develop -c ./scripts/package.sh` builds `dist/atorie-windows.zip`. Before it packages
  anything, it checks the imports of the three programs (see below). To copy the emotion file into
  `dist/atorie/` for your own use, pass its path: `./scripts/package.sh path/to/model.int8.onnx`. It checks the
  SHA-256 first. The file never goes into the zip, because it has no licence of our own to redistribute.

### Import rules

`scripts/package.sh` fails the build if:

- `atorie.exe` or `atorie-voice.exe` imports any of the six input APIs (`RegisterRawInputDevices`,
  `GetRawInputData`, `SetWindowsHookEx`, `GetAsyncKeyState`, `GetKeyboardState`, `RegisterHotKey`),
- `atorie.exe` or `atorie-input.exe` imports an audio API (WASAPI, waveIn/waveOut, DirectSound, Media Foundation
  and their DLLs),
- any program needs a DLL that is not one of Windows' own, or an import it cannot name, such as a delay-load
  table.

No DLL beyond Windows' own is needed.

### Voice engine choices

Section numbers refer to [docs/plans/voice.md](docs/plans/voice.md).

- **Capture:** `cpal` in shared mode (so OBS and Discord can use the microphone too), `rubato` to 16 kHz mono.
  Nothing allocates or locks in the audio callback.
- **Mouth gate:** Earshot opens quickly and Silero VAD confirms, both embedded. A level gate sits on top.
- **Mouth shape:** 12 MFCCs against vowel and closed-mouth templates built from CMU ARCTIC. Calibration is
  optional. Neural viseme models and OVRLipSync were rejected.
- **Emotion:** voice prosody always, and SenseVoiceSmall (INT8) when the file is present. SenseVoice's
  output is read only for its emotion and event rows, never decoded to text.
- **Runtime:** `rten` 0.28, pure Rust, so no `onnxruntime.dll` is needed. It is about 1.5 times slower than
  ONNX Runtime on the Mac test, and it can be swapped later behind one trait.
- **Protocol:** one JSON line per message, with only numbers leaving the child. The full protocol is in
  `docs/SPEC.md`.

### Decisions

- The character and the panel are web pages, the character drawn with three.js r128. There is no GPUI window.
  The panel docks in OBS as a Custom Browser Dock.
- The server binds to 127.0.0.1 only, and checks both the token and the Origin header.
- Tracking is off at every launch, and off means the input program is not running.
- Input is listen-only: no drivers, no injection, no hooks into game processes, no game memory.
- The Windows build is a cross-build from macOS. What has run on Windows is listed in Status.
- Riot games are the streamer's decision, after asking Riot support.

### Licences

Third-party works are listed in `licences/ATTRIBUTIONS.md`: three.js (MIT), Silero VAD (MIT), CMU ARCTIC
(attribution required) and the Rust crates. The package script writes `THIRD-PARTY-RUST.txt` from the locked
versions. The optional SenseVoiceSmall model is not included, and its licence is in the same file.

Open items before a public download: the project's own licence is not yet set in this repository, and some
Rust crates in the build (`rten`, `earshot`, `dasp_sample`) ship no licence file in their packages. The
package script lists them with their authors and repositories, and their licence texts must be added from
those repositories.
