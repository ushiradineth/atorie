#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root/app"

cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --release --target x86_64-pc-windows-gnu --locked

cd "$repo_root"
node --check tools/mock-server.mjs
node --check tools/shots.mjs
node --check tests/overlay.test.mjs
node --test tests/*.test.mjs
