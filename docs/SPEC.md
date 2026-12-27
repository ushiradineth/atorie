# Spec

## Shape

    Windows Raw Input -> app/ (Rust) -> ws://127.0.0.1:4747/ws -> overlay/ (OBS Browser Source)
                          |
                          GPUI control panel: outfit, mood, props, slant, pause

The app also serves `overlay/` over HTTP, so OBS needs only one URL: `http://127.0.0.1:4747/?stream&token=...`

### Why this split
- GPUI is a Rust UI framework and vgpu is a TypeScript WebGPU library for browsers and Node. They are different layers, not alternatives.
- An OBS Browser Source gives real per-pixel transparency with no window on screen. OBS window capture of a transparent native window is unreliable.
- GPUI draws with DirectX 11 on Windows. Drawing custom 3D inside it there needs a fork or an interop crate. The control panel does not need that.

## Protocol (app -> overlay, one JSON object per text frame)

| Message | Meaning |
|---|---|
| `{"t":"config","wear":"shu","mood":"auto","slant":11,"show":{"cat":1,"coffee":0,"lamp":0,"table":0,"mouse":1,"kb":1}}` | Send in full on connect, then on every change |
| `{"t":"block","id":4,"down":true}` | A key in that block went down. Send for every new key, even if the block is already held. Drop auto-repeat |
| `{"t":"block","id":4,"down":false}` | Send only when the LAST held key in that block is released (count held keys per block) |
| `{"t":"move","dx":12,"dy":-3}` | Raw mouse counts. Sum them and send at most 60 times a second |
| `{"t":"click","down":true}` | Left mouse button |
| `{"t":"release"}` | Let go of everything. Send on pause, session lock and device removal |

- `wear`: shu (goggles, the default), none (just hair), hoodie, beanie, nightcap, headset, aviator, catcap, lantern
- `mood`: auto, sad, hype, sleep
- `slant`: -25 to 25 degrees
- The overlay reconnects by itself and releases all keys when the socket closes.
- FPS games lock the cursor, so only movement is sent, never a screen position. The overlay eases the paw back to the centre between flicks. Sensitivity is the `.0022` in `buddy.move`.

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
- Even block ids hint at what is typed, so provide a pause hotkey and a visible paused state.

## Build order
1. **Input + server, no UI.** Rust binary: Raw Input with `RIDEV_INPUTSINK`, block mapping, HTTP and WebSocket server, serving `overlay/`. Done when Mope follows input in OBS while Notepad, then Minecraft, has focus.
2. **Control panel in GPUI.** Outfit, mood, prop toggles, slant, pause, copy OBS URL. Saves settings. Then tray icon and start with Windows.
3. **Package.** One exe with the overlay embedded.
4. **Optional: port the overlay to vgpu.** Only after 1 to 3 work, and in a separate folder until it matches `docs/reference/`.

## Check before relying on these
- **Vanguard (Valorant, League).** Riot blocks the Interception driver. No Riot statement approving a Raw Input listener was found. Finish and test with Minecraft first; the streamer decides about Riot games after asking Riot support.
- **Games run as administrator.** Test whether background Raw Input still arrives. If not, tell the user; do not silently ask for elevation.
- **WebGPU inside OBS.** It arrived on Windows around OBS 33, with reports of missing files in some versions. Before starting step 4, load a page in a Browser Source that requests an adapter and draws something: `navigator.gpu` existing is not proof. The current overlay uses WebGL and does not depend on this.

## Notes for a vgpu port
Everything on the character is generated in code in `overlay/index.html`; there are no model files.
- Shading: 3-step toon ramp (90, 190, 255 of 255) under one directional light plus ambient.
- Outlines: a second copy of each mesh, back faces only, pushed out along its normals by .045 (.028 for small parts), colour `#1c1733`.
- `loft()` builds hair, tail and hats: a tube with changing width along a curve.
- `tick()` holds all motion: springs, blinking, glasses sliding, falling asleep, the cat.
- Useful first step: split geometry, state and rendering into modules, with the three.js version still passing a visual check.
