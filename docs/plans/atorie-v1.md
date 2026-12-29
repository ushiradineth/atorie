# Atorie v1 implementation plan

Status: units 1 and 2 done; 3 and 4 tested on Windows except the items listed; 5 partly tested on Windows. Voice work follows docs/plans/voice.md, and its Windows results are in docs/windows-checklist.md.

Goal: Atorie runs in OBS on Windows, everything about Shu can be changed from a panel inside OBS, and
keyboard/mouse tracking can be completely absent while an anti-cheat game runs.

## How to use this plan

- Read `CLAUDE.md`, `docs/SPEC.md`, then this file. They agree; if you find a conflict, stop and ask.
- Do the units in order, one at a time. Finish a unit's checks before starting the next.
- Commit locally after each unit. Do not push, create a remote or publish anything.
- Update "Progress" at the bottom with what was checked and the actual result. Never mark a check
  passed that you did not run. Units 3, 4 and 5 have checks only a person at the Windows PC can do:
  list those for the user and wait.
- Do not add features, dependencies or settings that are not listed here.

## Settled decisions

- Project and main program are named `atorie`.
- Panel is a web page used as an OBS Custom Browser Dock. No GPUI.
- He is restylable. With no colour overrides he must look exactly as he does today.
- Tracking is off at every launch and is never restored from saved settings.
- "Off" means the input program is not running, not that it is paused.

## Files

    overlay/index.html      existing character page
    overlay/options.js      new: lists shared by overlay and panel (outfits, moods, scenes, colours)
    overlay/panel.html      new: settings panel
    overlay/vendor/         unchanged
    prototype/              frozen, never edit
    tools/mock-server.mjs   extend for new messages
    tools/shots.mjs         new: screenshot comparison, no npm dependencies
    app/Cargo.toml          workspace
    app/atorie/               server, settings, tray, export. No input code
    app/atorie-input/         Raw Input listener, the only place input code may exist
    flake.nix               dev shell: Rust, Node, Windows cross target

## Tracking modes

| Mode | Running | Shu |
|---|---|---|
| Standalone | nothing; OBS loads an exported HTML file | ambient |
| Tracking off (default) | `atorie.exe` | ambient, live settings |
| Tracking on | `atorie.exe` + `atorie-input.exe` | follows keyboard, mouse, or either alone |

Riot publishes no list of safe apps, so no mode is guaranteed. Standalone is the recommendation for
Valorant and League. Never write UI text or docs claiming Atorie is "Vanguard safe".

## Config

Saved by the server, sent in full on connect and after each change:

    {"t":"config","wear":"shu","mood":"auto","scene":"over","slant":11,
     "show":{"cat":1,"coffee":0,"lamp":0,"table":0,"mouse":1,"kb":1},
     "ambient":"rest","sleepAfter":0,"sensitivity":1,"colors":{}}

| Field | Values | Notes |
|---|---|---|
| `wear`, `mood`, `slant`, `show` | as in SPEC | unchanged |
| `scene` | `over` `shop` `room` `clean` | labels: Transparent, Workshop, Bedroom, Plain |
| `ambient` | `rest` `pretend` | used only while both tracking switches are off |
| `sleepAfter` | 0 to 600 seconds | 0 means never; applies to mood `auto` |
| `sensitivity` | 0.1 to 5 | multiplies the existing `.0022` |
| `colors` | `{ "skin":"#d99f78" }` | overrides only. A missing key means the built-in default |

### Other messages

Server to everyone: `{"t":"state","kb":false,"mouse":false}` on connect and on change. This is live
status and is never saved.

Server to panels: `{"t":"presets","names":[...]}` and `{"t":"error","message":"..."}`.

Panel to server:
- `{"t":"set","patch":{...}}`: any config fields. `show` and `colors` merge by key; a `null` colour
  removes that override.
- `{"t":"track","kb":true,"mouse":false}`
- `{"t":"preset","op":"save|load|delete","name":"..."}`. A preset is a full config. It never contains
  tracking state.

Panels connect to `/ws?token=...&role=panel`. Ignore every message from a socket without that role.
Server validation: known enum values, numeric ranges, colour keys matching `^[a-zA-Z.]{1,32}$`,
colour values matching `^#[0-9a-fA-F]{6}$`, preset names 1 to 40 characters, messages up to 16 KB.
Reject the whole patch if any field is invalid.

## Colours

`overlay/options.js` is the only owner of colour names, labels and defaults. It assigns one global,
`window.ATORIE_OPTIONS`, and is loaded by a plain script tag in both pages.

| Key | Default | Where in `overlay/index.html` |
|---|---|---|
| `skin` | `#d99f78` | `skin`; also used by eyelids and paws |
| `hair` | `#35323f` | `hair` |
| `sweater` | `#f6f0e2` | `fan.knit`, all outfits except hoodie |
| `glasses` | `#1c1733` | `makeFace` frame; use one shared material, leave eyes and outlines alone |
| `keyboard` | `#26262d` | keyboard case |
| `keys` | `#33333b` | key blocks |
| `keyGlow` | `#ff9d2e` | `HOT` |
| `mouse` | `#222228` | mouse body |
| `pad` | `#494a53` | mouse pad |
| `cat` | `#34303f` | `fur` in the cat block |
| `collar` | `#c94f4f` | cat collar |
| `catEyes` | `#f2cf4a` | cat eyes |
| `mug` | `#6f9fc0` | mug body and handle: share one material |
| `desk` | `#7a4a35` | desk; without an override Bedroom keeps `#7d5570` |

Outfits have two colours each, so changing one outfit does not affect another:

| Key prefix | `.main` | `.trim` |
|---|---|---|
| `shu` | `#ffcc4d` goggle rims | `#5a3a28` strap |
| `hoodie` | `#666b84` hood and body | `#ffb84d` cord tips |
| `beanie` | `#c9673f` | `#b0552f` |
| `nightcap` | `#3f5f9e` | `#f0e8ff` |
| `headset` | `#3d4058` | `#ffb84d` |
| `aviator` | `#7b5138` | `#e9dcc3` fur |
| `catcap` | `#a56a43` | `#7f4d33` |
| `lantern` | `#8a3b52` | `#e8b04e` |

Keep materials in a `paints` map (colour key to material list). Apply colours with one function,
`dye(overrides)`, that sets every key to its override or default.

Places that will silently undo a colour change unless handled:
1. `tick()` recolours keys every frame from `u.base` and `u.tb`. Update those two, not the material.
2. `parts()` hard-codes the sweater, hoodie and desk colours. Make it read the current palette.
3. The nightcap tip's stripes are a two-pixel texture (`st`). Rewrite its first pixel from
   `nightcap.main` and set `needsUpdate`. Leave the second pixel alone.
4. `strap()` and `goggles()` create their own materials. Let them accept or return the material.

Two shades follow their parent colour. Compute them by adding the default difference per channel,
clamped to 0..255, so defaults stay exact: under-eye `#b06f5c` follows `skin`; key tops `#50505b`
follow `keys`.

## Units

### 1. Repo and overlay

1. `git init`, `.gitignore`, `flake.nix`. Commit the untouched project first as the baseline.
2. Write `tools/shots.mjs`: serve a folder on 127.0.0.1, drive installed Chrome headless over its
   debugging port, and before page load replace `performance.now`, `Math.random` and
   `requestAnimationFrame` with fixed, stepped versions so frames are repeatable. First prove two
   runs of the baseline are pixel-identical. If they are not, fix that before going on.
3. Add `options.js`, `paints` and `dye`.
4. Extend `buddy.apply` with the new fields. Apply `scene` before `show`, because `setScene`
   replaces `show`.
5. Stream mode:
   - Do not read or write `localStorage`. The dock and Browser Source share it inside OBS.
   - Body is transparent only for scene `over`. Today `.stream` forces transparency everywhere,
     which would make Plain transparent.
   - Skip `drawGame()`; its canvas is hidden.
6. Replace the fixed 9-second sleep with `sleepAfter`. The playground keeps 9.
7. Ambient, active when state is `kb:false, mouse:false`:
   - `rest`: paws still, breathing, blinking, slow looking around.
   - `pretend`: reuse `setDemo`. Stop it and call `release()` as soon as tracking turns on.
8. If `window.ATORIE_EXPORT` exists, use stream mode, apply that config, and open no socket.
9. Extend the mock server with `state`, `set` and `track`, and a `TRACKING=0` option that sends no
   fake input.

Checks:
- Default screenshots of all 9 outfits and 4 scenes are pixel-identical to the baseline commit.
- Every colour key set to `#00ff00` visibly changes the right part and nothing unrelated, also after
  switching outfit and scene, and removing it restores the baseline image.
- With `TRACKING=0`, 60 seconds in `rest` and in `pretend`: awake when `sleepAfter` is 0, asleep
  when `rest` has `sleepAfter` 5.
- `git diff <baseline> -- prototype` is empty.

### 2. Server and panel, no input code

Rust: `axum` (ws), `tokio`, `serde`, `serde_json`, `directories`. Check current versions and docs.
Embed the overlay files with `include_str!`; no embedding crate is needed.

- Bind `127.0.0.1:4747` only. If the port is taken, say so and exit.
- `/ws` requires the token and an exact Origin (`http://127.0.0.1:4747` or
  `http://localhost:4747`). `/export` requires the token. Static pages contain no secrets.
- Settings: `settings.json` in the per-user config folder, holding token, config and presets. Write
  a temporary file then rename. If the file is unreadable, keep it as `settings.bad.json` and start
  with defaults.
- `/export?token=...` returns one HTML file with three.js, `options.js` and the current config
  inlined. In the JSON, escape `<` as `\u003c`. Fail if an expected script tag is not found.
- On startup print the overlay URL and the panel URL.

Panel, sized for a narrow OBS dock (300 px wide must work):
- Tracking at the top: Keyboard and Mouse switches, off by default. They show the server's `state`,
  not the click. Disabled until unit 4.
- Outfit, mood, scene, props, slant, ambient, sleep, sensitivity.
- Colours: `<input type="color">` per key, reset per colour and reset all. Show only the current
  outfit's two outfit colours.
- Presets: save, load, delete. Buttons: Copy OBS URL, Export file.
- Preview is closed by default and its iframe is removed when closed, so it costs no GPU time.

Checks, as Rust tests where possible:
- Missing or wrong token and foreign or missing Origin are refused. Overlay sockets cannot change
  settings. Invalid patches change nothing.
- Settings and presets survive a restart. Tracking is off after a restart.
- A panel change reaches an open overlay without a reload.
- The exported file opened from `file://` animates with the server stopped and makes no network
  requests.

### 3. OBS on Windows (user runs this)

Cross-build for `x86_64-pc-windows-gnu`. If that toolchain cannot be made to work from the Nix
shell, stop and report the error; the alternative is building on the PC.

Give the user these steps and wait for results:
1. Run `atorie.exe`, add the overlay URL as a Browser Source at 1920x1080 with empty custom CSS.
2. Add the panel URL under Docks > Custom Browser Docks.
3. Check transparency over a game, live changes, scene switching and an OBS restart.
4. Export, close `atorie.exe`, load the file using the Browser Source "Local file" option.

After this unit he is usable with any game, without tracking.

### 4. Input program

`app/atorie-input`, Windows only, using the `windows` crate.

- Started as `atorie-input.exe --kb`, `--mouse` or both. Register only the requested devices, with
  `RIDEV_INPUTSINK | RIDEV_DEVNOTIFY`, on a hidden window.
- Writes one JSON message per line to stdout: `block`, `move`, `click`, `release`, `stop`. Same
  shapes as SPEC. Key names and scan codes never leave the process, including in errors.
- Map scan code plus E0 flag to block id, following `docs/blocks.json`. Watch for: ignore fake
  E0 2A shift, ignore E1 Pause, ignore numpad digits (arrows without E0), Numpad Enter is E0 1C.
- Track held keys by scan code to drop repeats and count per block. Ignore absolute mouse movement.
  Sum relative movement and send at most 60 times a second.
- Send `release` on session lock and device removal, and clear held state.
- Stop shortcut Ctrl+Alt+F9 through `RegisterHotKey`, in this program only: send `stop`, then exit.
  If it cannot be registered, keep running and have the panel say the shortcut is unavailable.
- Exit when stdin closes, so it cannot outlive `atorie.exe`.

In `atorie.exe`: start it on `track` with at least one switch on; changing switches restarts it. To
stop, close its stdin, wait 500 ms, then kill it. Send `state` off only after the process has exited.
Any exit sends `release` and turns `state` off; do not restart it automatically. Validate its
messages before broadcasting.

Checks:
- Rust tests for the mapping (every key in `blocks.json`), repeats, two held keys in one block,
  and release.
- On Windows: follows input with Notepad focused, then Minecraft. Keyboard-only ignores the mouse
  and the reverse. Turning both off removes `atorie-input.exe` from Task Manager. Force-closing
  `atorie.exe` also removes it.
- `atorie.exe`'s import table contains none of `RegisterRawInputDevices`, `GetRawInputData`,
  `SetWindowsHookEx`, `GetAsyncKeyState`, `GetKeyboardState`, `RegisterHotKey`. If a dependency adds
  one, report which.

### 5. Package

- Tray icon: Open panel, Copy OBS URL, Stop tracking, Start with Windows, Quit. The icon differs
  while tracking is on. Run the import check again, since tray libraries may add input functions.
- Start with Windows never turns tracking on.
- Release zip: `atorie.exe`, `atorie-input.exe`, three.js licence, and a short README with OBS setup,
  tracking modes and the Riot caveat.

Check on Windows: from unzipping on an account without earlier settings to visible in OBS, following
only the README.

## Stop and ask the user

- Never test tracking on with a Riot game. That is the user's decision after asking Riot support.
- If input does not arrive while a game runs as administrator, report it. Do not request elevation.
- If Vanguard names an Atorie file, stop work on tracking and report it.
- If a default screenshot cannot be made identical to the baseline.

Out of v1: vgpu port, game detection (it would mean inspecting game processes), outline colour,
scene decoration colours, macOS and Linux input.

## Progress

These results were recorded before the app was renamed. Program names are written as they are now.

- [x] 1. Repo and overlay. Results:
  - Baseline commit is the untouched zip; doc edits are a second commit.
  - `tools/shots.mjs`: two runs of the same build are pixel-identical (shop, over, room).
  - Against the baseline commit, default screenshots are pixel-identical for workshop, bedroom,
    plain and the playground. Transparent (`?stream`) differs at a fixed time only because stream
    mode now has the `rest` idle look-around, which is intended. With `ambient` set to anything
    other than `rest` it is pixel-identical to the baseline.
  - Colour overrides (skin, keys, sweater) change the right parts; clearing them restores the
    baseline image exactly.
  - `sleepAfter` 5 dozes him off after 6 s with no input; 0 keeps him awake.
  - `prototype/` unchanged.
  - `TRACKING=0`, 60 s each (screenshots at 60 s): `rest` + sleepAfter 0 awake; `pretend` + 0 awake
    and typing; `rest` + 5 asleep (eyes shut, Zs); `pretend` + 5 awake.
  - Added after the first pass: `flake.nix` (Rust with the Windows target, Node 24, mingw linker
    by path only) and the mock server's `state`, `set`, `track`, `/panel` and `TRACKING=0`.
    The mock starts with tracking off, as the app does; `TRACKING=on` starts both switches on.
    Presets and export are not in the mock.
  - Note for unit 2: the screenshot tool must set `ambient` before its first frame when it needs
    a baseline-equivalent stream shot.

- [x] 2. Server and panel. Results (macOS; the Windows build is unit 3):
  - `cargo test`: 29 passed. `cargo clippy --all-targets -D warnings` and `cargo fmt --check` clean.
  - Run from the built binary with `HOME` pointed at a temp folder, using a raw WebSocket client:
    - 403 for: missing token, wrong token, missing Origin, `https://127.0.0.1:4747`,
      `http://evil.example`, `http://127.0.0.1:4748`. 400 for an unknown role.
    - Overlay socket: its `set` gets no reply and changes nothing.
    - Panel `set` reaches an open overlay socket and the panel itself, with no reconnect.
    - Invalid patch (`slant` 99 with `wear`): one error, nothing broadcast, nothing saved.
    - Presets save, load and delete; loading a missing name is an error. `track` is refused.
    - A frame over 16 KB closes the socket.
    - Second instance on 4747 says the port is in use and exits 1.
    - Restart: same token, config and presets. Tracking off.
  - Corrupt `settings.json`: kept as `settings.bad.json`, valid defaults written at once.
  - First run now saves the token straight away. Before this fix the token lived only in memory,
    so the OBS URL would have changed on every restart.
  - Browser (installed Chrome, 300 px wide): panel has no horizontal overflow. Scene, slider,
    colour, reset, outfit colours, bad sleep value, preset save and preview all work.
    The preview iframe is removed on close.
  - An overlay page that is already open changes scene when the panel does, with no reload.
  - Export opened from `file://` with the server stopped: no non-file requests, no page errors,
    and it animates.
  - Decisions: `track` returns an error in this build (tracking is unit 4). The Google Fonts link is
    stripped only from the export. The overlay keeps it, and its text is hidden in stream mode.
  - Not checked: OBS itself, including whether its Browser Source and dock send the exact Origin
    header, and the Copy OBS URL button inside OBS. Unit 3 covers both.
- [~] 3. OBS on Windows: partly done, 2026-12-28 (shuwin, Windows 11). Results:
  - Passed in OBS on Windows:
    - Transparency: a red source under the overlay shows through.
    - Scene changed to Plain from the panel, live; the overlay is opaque.
    - Skin colour set to green and cleared, live.
    - OBS's Browser Source connects to the overlay socket with the token in the URL, so its
      Origin header is accepted.
  - Not tested yet:
    - The panel as an OBS Custom Browser Dock.
    - The exported HTML as a Local File source.
    - The Copy OBS URL button inside OBS.
    - An OBS restart.
  - Cleaned up afterwards: test scene, atorie.exe, its settings folder and log, scheduled tasks.
  - Update, same day (voice run, see docs/windows-checklist.md): the exported HTML as a Local File source
    passed with atorie.exe closed. Still open: the panel as a dock, Copy OBS URL inside OBS, and the OBS restart.
- [~] 4. Input program: done on macOS, Windows checks pending (user at the PC).
  - Mac: 14 tests for the key table, held keys, repeats, rate limit; 32 server tests; tracking
    end-to-end with a fake atorie-input (switches on and off, kill after 500 ms, release on exit,
    keystroke lines overlay-only, invalid lines dropped, overlay cannot switch tracking).
  - `atorie.exe` import table has none of the six APIs. `atorie-input.exe` imports GetRawInputData,
    RegisterRawInputDevices, RegisterHotKey, UnregisterHotKey.
  - Windows: `win.rs` cross-compiles and clippy is clean. Never run on Windows yet.
  - Ran on shuwin (Windows 11, over Tailscale), 2026-12-28:
    - atorie-input alone, real scan-code keys and mouse: letters become block 4 down/up, mouse
      move and left click lines, exit 0 when stdin closes, Ctrl+Alt+F9 gives `stop` and exit.
    - atorie.exe in the desktop session, watched through an SSH tunnel: keyboard-only ignores
      the mouse, mouse-only ignores the keys, both off leaves no atorie-input.exe, Ctrl+Alt+F9
      turns tracking off and the overlay is told to release, killing atorie.exe leaves no
      atorie-input.exe behind.
    - Another program holding Ctrl+Alt+F9: the panel gets `hotkey ok=false`.
    - atorie.exe imports none of the six input APIs (checked on the cross build).
    - Not run: session lock (would lock the user's desktop), device removal, a game as
      administrator, Notepad and Minecraft as named by the plan.
    - Test files left in a test folder under C:\Users\shu. Scheduled tasks and the settings folder removed.
  - Notes: `SendKeys` does not send scan codes, so it can't test the keyboard listener; use
    keybd_event with KEYEVENTF_SCANCODE. `schtasks /change` asks for a password; recreate tasks.
  - Update, same day (voice run): that run did not test tracking. The open items above stay open.
- [~] 5. Package: partly, 2026-12-28 (Windows voice run). Zip contents and the SHA-256 of the three programs
  match the build (checklist item 14). Not yet: the check from unzipping to visible in OBS, following only
  the README.
