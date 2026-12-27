# Mope desk buddy

A cartoon character for live streams. He copies the streamer's keyboard and mouse in real time and appears in OBS as a see-through overlay. Target: Windows + OBS. Games: Minecraft, Valorant, League of Legends.

Read `docs/SPEC.md` before writing code. It holds the protocol, the design decisions and the build order.

## What is here
- `overlay/`: the working character page (three.js r128, vendored). Open normally for the full playground; add `?stream` for OBS mode.
- `tools/mock-server.mjs`: stands in for the desktop app. `node tools/mock-server.mjs`, then open the URL it prints.
- `docs/blocks.json`: key name (KeyboardEvent.code) to keyboard block id.
- `docs/reference/`: how he should look.
- `prototype/index.html`: the approved design, frozen. Never edit; compare against it.
- `app/`: does not exist yet. The Rust desktop app goes here.

## Rules
- The character's look is approved. Do not restyle him unless asked.
- Never log, store or transmit which key was pressed. Only block ids leave the input module.
- Input is listen-only: no drivers, no injection, no hooks into game processes, no reading game memory.
- The server binds to 127.0.0.1 only, and checks both the token and the Origin header.
- Check current crate and package versions and docs before using an API. GPUI is pre-1.0 and changes often.
