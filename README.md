<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/brand/icon-white.svg">
    <img src="docs/brand/icon-black.svg" alt="Atorie logo: 手, the character for hand" width="128" height="128">
  </picture>
</p>

# Atorie

Atorie is a small program that puts Shu, a sleepy character at a desk, in your stream. He copies your hands,
voice and mood. It is made for Windows and OBS.

Atorie is アトリエ, Japanese for workshop. The character is Shu.

Formerly Mope: the first start copies your settings from `%APPDATA%\mope` and leaves that folder as it was,
so the old version still works. This copy worked on Windows 11 on 2026-12-29.

![Shu at his desk in the Workshop scene, typing, with a cat, a lantern and a mug](docs/reference/workshop.png)

The picture shows his page opened in a web browser. In OBS the buttons are hidden.

This repository holds source code only. There is no download: you build the programs yourself.

## What he does

- **Copies your hands.** With tracking on, his paws press keys and move the mouse as you do.
- **Talks when you talk.** With voice on, his mouth follows your voice.
- **Follows your mood, roughly.** With the optional emotion model, your voice can make him happy, excited,
  angry, sad or surprised, and he laughs. Read [Limits](#limits) first.
- **Keeps you company.** With tracking off, he breathes, blinks and looks around, and can fall asleep.
- **Dresses up.** A panel inside OBS changes his outfit, colours, scene, props and mood, and saves presets.
- **Runs without the program, too.** The panel can export him as one HTML file that OBS plays by itself. The
  file has no voice and no keyboard or mouse.

He is see-through, so your game shows behind him.

## Privacy

- **Audio** is never stored, logged or sent anywhere. Speech is never turned into text. Only numbers leave
  the voice program, such as how open the mouth is, the mood and the sound level. The one exception is your
  microphones' names and IDs, which go to the panel so that you can pick one.
- **Which key you press** never leaves the input program. It sends only one of 11 keyboard areas. Areas still
  hint at what you type, so turn tracking off before you type a password.
- **This PC only.** The server listens on 127.0.0.1. A page needs your secret token and the right origin to
  connect to it.
- **Off at every launch.** Tracking and voice both start off. Off means that program is not running.
- **Listen only.** The input program sends no keys to other programs, installs no driver and reads no game
  memory.
- **Settings** stay in `%APPDATA%\atorie`: the token, presets, microphone choice and calibration numbers.
- **One outside request.** The page that OBS shows loads a font from Google Fonts. The exported file does not.

## Build and run on Windows

You end up with three programs that must stay in the same folder:

| Program | What it does |
|---|---|
| `atorie.exe` | The server. Shows the character, the panel and the export. Keep it running while you stream. |
| `atorie-input.exe` | Keyboard and mouse tracking. Runs only while a tracking switch is on. |
| `atorie-voice.exe` | Microphone and mouth. Runs only while Voice is on. |

### Build on a Mac, run on Windows

This is the way that has been tested. You need [Nix](https://nixos.org/download/) with flakes turned on.

```sh
git clone https://github.com/ushiradineth/atorie.git
cd atorie
nix develop -c ./scripts/package.sh
```

This writes `dist/atorie-windows.zip`. Copy it to the Windows PC, unzip it and double-click `atorie.exe`.

### Build on the Windows PC

**Not tried.** Install [Git](https://git-scm.com/) and [Rust](https://rustup.rs/), with the Visual Studio
C++ build tools that the Rust installer asks for. Then, in PowerShell:

```powershell
git clone https://github.com/ushiradineth/atorie.git
cd atorie\app
cargo build --release --locked
.\target\release\atorie.exe
```

The three programs are in `atorie\app\target\release`.

### What you should see

A black window opens and prints two lines. Keep it open: closing it stops Atorie.

```text
Overlay (OBS Browser Source): http://127.0.0.1:4747/?stream&token=...
Panel (OBS Custom Browser Dock): http://127.0.0.1:4747/panel?token=...
```

The addresses hold your secret token. Do not show this window on stream.

The programs are not code-signed, so Windows may warn about an unknown publisher.

## Add him to OBS

1. **Overlay.** In OBS, add a **Browser** source. Paste the address from the `Overlay` line. Set the width to
   1920 and the height to 1080. Leave **Custom CSS** empty.
2. **Panel.** Go to **View > Docks > Custom Browser Docks**. Name it Atorie and paste the address from the
   `Panel` line.
3. Use the panel to change his look. Changes show at once.

The overlay has been tested in OBS 33.0.3. The panel has not been tested as an OBS dock yet. You can also
open the panel address in a web browser.

### Turn on tracking

In the panel's **Tracking** section, turn on **Keyboard**, **Mouse** or both. Turning both off stops the input
program. **Ctrl+Alt+F9** turns tracking off from anywhere. If another program already uses that shortcut, the
panel says so.

### Turn on voice

1. In the panel, turn on **Voice** and choose your microphone with **Microphone**.
2. Speak. The **Level** meter should move and his mouth should open.
3. Use headphones if you can. The program cannot tell your voice from game sound on speakers.
4. **Calibration** is optional and takes about 25 seconds. Press **Start**, stay silent for 3 seconds, talk
   normally for 10 seconds, then hold the vowel in *father*, *see*, *food*, *bed* and *go* for 2 seconds each.
   **Reset calibration** goes back to the standard setting.

| Setting | What it does |
|---|---|
| Mouth size | How far the mouth opens for loud speech. |
| Noise gate | Quieter than this, the mouth stays shut. |
| Voice sets mood | Off keeps his mood under your manual control. |
| Sensitivity | How easily your voice changes his mood. Higher means more changes. |
| Hold | How long a mood stays before another can replace it, from 1 to 20 seconds. |
| Moods from voice | Turns each mood, and laughter, on or off. |

## Optional emotion model

The mouth works without it. Without it, your voice only moves his mood between calm and excited.

The model is SenseVoiceSmall by FunAudioLLM, converted to ONNX by csukuangfj of the sherpa-onnx project. It
is **not included**. It has its own
[licence](https://github.com/QwenAudio/SenseVoice/blob/main/MODEL_LICENSE.md), and the converted file states
no licence of its own, so this project does not pass it on. Atorie never downloads anything itself.

1. Download
   [`model.int8.onnx`](https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main/model.int8.onnx)
   (about 239 MB).
2. Check it in PowerShell (this command has not been run on Windows):

   ```powershell
   Get-FileHash .\model.int8.onnx -Algorithm SHA256
   ```

   The result must be `c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51`.
3. Rename it to `sensevoice-small.int8.onnx` and put it next to `atorie-voice.exe`.
4. Turn Voice off and on. The panel should say **On. Using the emotion model.**

It costs memory and CPU. On Windows 11, playing a recorded speech file, the voice program peaked at about
509 MB of memory and used about 19% of one CPU core. Without the model it peaked at 16 to 21 MB and used 2 to
5% of one core.

## Limits

- **He often gets your mood wrong or misses it.** On test recordings by other people, he shows the right mood
  within 4 seconds for about 44% of happy or excited clips, 60% of angry clips and 29% of sad clips. The clips
  are acted, from four speakers. These figures use the emotion model.
- **Ordinary talk is worse.** On TV dialogue, when he named an emotion, it was the right one 43% of the time.
  On calm reading he still changed mood 2 to 4 times a minute. Turn off **Voice sets mood** if that bothers
  you.
- **Live speech is not tested** through a real microphone, for the mouth or the mood.
- **English only.** Other languages are not tested.
- **Anti-cheat is not tested.** Riot Games (Valorant, League of Legends) use the Vanguard anti-cheat, and no
  statement from Riot allows a keyboard and mouse listener like this one. Ask Riot support before you use
  Atorie with their games. For those games the safer choice is the exported file, with Atorie closed. Atorie
  does not claim to be "Vanguard safe".
- **Games run as administrator** may not pass their input to Atorie, which does not ask for administrator
  rights. This is not tested.
- **Lip sync** is estimated from Mac tests: the mouth moves about 40 ms after the sound, sometimes 80 ms. OBS
  may add its own delay. There is no delay setting.

The figures come from [mood calibration](docs/plans/mood-calibration.md) and the
[voice plan](docs/plans/voice.md).

## Troubleshooting

| Problem | What to do |
|---|---|
| `port 4747 is already in use` | Close the other program, or run `atorie.exe --port 4748` (not tried on Windows) and use the new addresses in OBS. |
| The overlay or panel is blank | Check that the black window from `atorie.exe` is still open. |
| The mouth stays shut | Check that the **Level** meter moves. Check that the microphone is not muted on the device, raise its level in Windows, or lower **Noise gate**. |
| Windows blocks the microphone | Turn on **Settings > Privacy & security > Microphone** access for desktop apps. |
| The panel says **On. Using basic mode.** | The emotion model is missing or misnamed. See [Optional emotion model](#optional-emotion-model). |
| Tracking sees nothing in one game | The game may run as administrator. See [Limits](#limits). |
| He lags in OBS | See below. |

If he lags, do these in order:

1. In OBS, go to **Settings > Advanced** and tick **Enable Browser Source Hardware Acceleration**. Restart
   OBS. Without it your processor draws him, which is many times slower.
2. In the Browser source's properties, make the width and height no bigger than you need. Set it to 30 fps if
   60 is too much. Do not go below 30.
3. Cap your game's frame rate, for example at your monitor's refresh rate.

He also lowers his own picture quality when frames arrive late. To see what your setup manages, add `&stats`
to the end of the overlay address. The top left corner then shows frames a second, the quality level (0 is the
full look, 6 the simplest) and the graphics renderer. Remove it before you go live.

These steps come from Mac measurements. They are not yet tested on Windows with OBS beside a game.

## Status

Tested on Windows 11 with OBS 33.0.3, on 2026-12-28. The full list, with each result, is in the
[Windows checklist](docs/windows-checklist.md).

The app has been renamed since then, and those results were measured before that. On 2026-12-29 the renamed
`atorie.exe` was started once on Windows 11 beside real old settings, from the logged-in desktop session: it
copied the token, microphone choice and look, left the old settings file unchanged, kept the address already
saved in OBS right, and the overlay page answered; there were no saved presets or saved calibration. Still
**untested** in the renamed programs: OBS connecting, the panel, a saved calibration or real presets being
carried over, and tracking and voice.

**Passed:**

- In OBS, the overlay is see-through, and a source behind it shows through. Scene and colour changes from the
  panel show at once, and the Browser source connects.
- The exported file shows as a Local File source with Atorie closed, and it has no outside links or Google
  Fonts.
- Tracking: the keyboard-only and mouse-only switches each ignore the other input. Turning both off stops the
  input program. Ctrl+Alt+F9 stops tracking, and killing `atorie.exe` leaves no input program running. When
  another program holds Ctrl+Alt+F9, the panel reports it.
- The input program follows real keys and mouse movement: letters reach the keyboard areas, and the mouse
  moves show.
- The zip's files match the build, and the three programs have the expected SHA-256.
- The voice program lists microphones and exits. A recorded speech file opens the mouth in every phrase and
  closes it in every pause. With the emotion model, the model loads with no fault.
- The voice program exits 4 to 20 ms after its input closes. Voice off stops it in about 43 ms, and no copy is
  left running.
- Memory and CPU are in [Optional emotion model](#optional-emotion-model).

**Partly:** the real microphone was found and opened, but voice reported `silent`. Windows' own meter also
read zero while other programs had the microphone open. The microphone was most likely muted on the device.
So live speech through a real microphone is still untested.

**Still open:**

- Live speech through a real microphone. This comes first.
- The panel as an OBS dock, the **Copy OBS URL** button inside OBS, and an OBS restart.
- Mood: the emotion model checked from the panel, and a test with a clearly happy or angry voice.
- Killing `atorie.exe` with voice on, and the order of what the panel receives on connect.
- Unplugging the microphone, changing the default microphone, OBS and Discord sharing it, exclusive mode, and
  blocked microphone access.
- CPU next to a game, lip sync by eye, and anti-cheat.
- Keyboard and mouse tracking in Notepad and Minecraft, session lock, device removal, and a game run as
  administrator.

## Development

| Path | What it is |
|---|---|
| `overlay/` | The character page (three.js r128, vendored) and the panel. `?stream` is OBS mode. |
| `app/atorie` | The server, settings and export. It contains no input code. |
| `app/atorie-input` | Keyboard and mouse listener. The only place input code may exist. |
| `app/atorie-voice` | Microphone, mouth and emotion. The only place microphone code may exist. |
| `tools/` | Mock server, screenshot and measurement tools, voice templates. |
| `tests/` | JavaScript tests: overlay, panel, character and end to end. |
| `scripts/` | `check.sh` (everything) and `package.sh` (the Windows zip). |
| `docs/` | The [spec](docs/SPEC.md), the plans, pictures and logo. |
| `prototype/` | The first design, frozen to compare against. |

`nix develop` opens a shell with Rust (and the Windows target), Node and a headless Chromium. These commands
are run on a Mac, from the top folder of the repository.

Work on the pages with a stand-in for the server, then open the address it prints:

```sh
nix develop -c node tools/mock-server.mjs
```

Run the real server. Tracking needs Windows.

```sh
nix develop -c cargo run --manifest-path app/Cargo.toml -p atorie
```

Check everything (format, Clippy, Rust tests, the Windows cross-build and the JavaScript tests):

```sh
nix develop -c ./scripts/check.sh
```

Run only the end-to-end test. It feeds a sound file to the voice program and never opens a microphone:

```sh
nix develop -c node --test tests/end-to-end.test.mjs
```

Build the Windows zip. To also copy your downloaded emotion model into `dist/atorie/`, add its path. The model
never goes into the zip.

```sh
nix develop -c ./scripts/package.sh path/to/model.int8.onnx
```

`package.sh` fails if `atorie.exe` or `atorie-voice.exe` imports a keyboard or mouse input API, if
`atorie.exe` or `atorie-input.exe` imports an audio API, or if any program needs a DLL that does not come with
Windows.

## Licences

Atorie is under the [MIT licence](LICENSE). Third-party parts keep their own licences:

| Part | Where | Licence |
|---|---|---|
| three.js r128 | `overlay/vendor/three.min.js` | [MIT](overlay/vendor/three.LICENSE) |
| Silero VAD | `app/atorie-voice/assets/silero_vad.onnx` | [MIT](licences/Silero-VAD-MIT.txt) |
| CMU ARCTIC speech clips, and the vowel templates made from CMU ARCTIC | `app/atorie-voice/tests/clips/`, `app/atorie-voice/assets/vowels.json` | [CMU, with attribution](licences/CMU-ARCTIC-COPYING.txt) |
| Rust crates | Downloaded when you build | Each crate's own |
| SenseVoiceSmall (optional) | Not included | Its own, see above |

More detail is in [attributions](licences/ATTRIBUTIONS.md) and the
[test clip notes](app/atorie-voice/tests/clips/ATTRIBUTION.md).

This repository offers no built programs. If you share your own build, include `LICENSE`, and add the licence
texts for the `rten` crates, `earshot` and `dasp_sample`: their packages ship no licence file. `package.sh`
lists each one with its authors and repository.
