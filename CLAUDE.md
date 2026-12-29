# Atorie

A cartoon character, Shu, for live streams. He copies the streamer's keyboard and mouse in real time and appears in OBS as a see-through overlay. Target: Windows + OBS. Games: Minecraft, Valorant, League of Legends.

Read `docs/SPEC.md` (design, protocol, security) and `docs/plans/atorie-v1.md` (build order, checks, progress) before writing code.

## What is here
- `overlay/`: the working character page (three.js r128, vendored). Open normally for the full playground; add `?stream` for OBS mode.
- `tools/mock-server.mjs`: stands in for the desktop app. `node tools/mock-server.mjs`, then open the URL it prints.
- `docs/blocks.json`: key name (KeyboardEvent.code) to keyboard block id.
- `docs/reference/`: how he should look.
- `prototype/index.html`: the approved design, frozen. Never edit; compare against it.
- `app/`: Rust workspace with `atorie` (server, settings, tray), `atorie-input` (keyboard and mouse listener), and `atorie-voice` (voice child).
- `tests/`: JavaScript regression tests for the overlay.
- `scripts/check.sh`: the full format, lint, test, cross-build and JavaScript check command.

## Rules
- The character's default look is approved and must not change. Users can recolour him through settings; with no overrides he looks exactly like the baseline.
- Never log, store or transmit which key was pressed. Only block ids leave the input module.
- Input code exists only in `app/atorie-input`. Tracking is off at every launch, and off means that program is not running.
- Microphone code exists only in `app/atorie-voice`. Voice is off at every launch, and off means that program is not running.
- Voice never stores, logs or transmits audio, transcripts or model text. Only the derived numbers in the voice protocol may leave the child; mic identifiers and names are private panel-only metadata.
- Input is listen-only: no drivers, no injection, no hooks into game processes, no reading game memory.
- The server binds to 127.0.0.1 only, and checks both the token and the Origin header.
- Check current crate and package versions and docs before using an API.
- Run `nix develop -c ./scripts/check.sh` to check the project.
