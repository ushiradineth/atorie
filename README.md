# Mope

Mope is a customizable animated character overlay for OBS, with a local settings panel and optional keyboard and mouse tracking. This baseline was imported from the `mope` project at commit `ad87210`.

Enter the development shell with `nix develop`. Run the server from `app/` with `cargo run -p mope`. Run the complete format, lint, test, Windows cross-build and overlay check with `nix develop -c ./scripts/check.sh`; the shell provides a pinned Chromium headless browser for picture tests, while an explicit `CHROME` overrides it. The Windows release executables are written to `app/target/windows/x86_64-pc-windows-gnu/release/`.
