#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
model=""
assets=""
full=0
grid=0
cache=""
result=0
model_tests=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --model) model="$2"; shift 2 ;;
    --assets) assets="$2"; shift 2 ;;
    --full) full=1; shift ;;
    --grid) grid=1; shift ;;
    --cache) cache="$2"; shift 2 ;;
    *) printf 'Usage: voice-eval.sh [--model FILE] [--assets DIR] [--full] [--grid] [--cache DIR]\n' >&2; exit 2 ;;
  esac
done
if [ -n "$model" ]; then
  expected=c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51
  if ! actual="$(shasum -a 256 -- "$model" 2>/dev/null | cut -d ' ' -f 1)"; then
    printf 'SenseVoice file is unreadable; evaluation refused\n' >&2
    exit 1
  fi
  if [ "$actual" != "$expected" ]; then
    printf 'SenseVoice SHA-256 mismatch; evaluation refused\n' >&2
    exit 1
  fi
  export ATORIE_SENSEVOICE_MODEL="$(cd "$(dirname "$model")" && pwd)/$(basename "$model")"
  printf 'SenseVoice SHA-256 verified\n'
  model_tests=(--include-ignored)
else
  printf 'SKIP optional SenseVoice tests: supply --model FILE\n'
fi
if [ -n "$assets" ]; then
  export ATORIE_VOICE_ASSETS="$(cd "$assets" && pwd)"
  if [ -f "$ATORIE_VOICE_ASSETS/silero/silero_vad.onnx" ]; then
    export ATORIE_SILERO_MODEL="$ATORIE_VOICE_ASSETS/silero/silero_vad.onnx"
  fi
fi
if [ -n "$cache" ]; then
  export ATORIE_VOICE_CACHE="$cache"
fi
cd "$root"
cargo test --manifest-path app/Cargo.toml --release --locked -p atorie-voice --lib emotion::tests -- --nocapture --test-threads=1 "${model_tests[@]}"
cargo test --manifest-path app/Cargo.toml --release --locked -p atorie-voice --test emotion -- --nocapture --test-threads=1
if [ "$full" -eq 1 ]; then
  if [ -z "$assets" ] || [ -z "$model" ]; then
    printf 'Full evaluation needs both --model and --assets (see tools/voice-eval.md)\n' >&2
    exit 2
  fi
  # The paced reading measures CPU and lag, so it runs alone, after the others.
  if ! cargo test --manifest-path app/Cargo.toml --release --locked -p atorie-voice --lib emotion::evaluation -- --ignored --nocapture --test-threads=1 --skip grid_experiment --skip neutral_reading_and_cpu_paced; then
    result=1
  fi
  if ! env -u ATORIE_VOICE_CACHE cargo test --manifest-path app/Cargo.toml --release --locked -p atorie-voice --lib emotion::evaluation::neutral_reading_and_cpu_paced -- --ignored --nocapture --test-threads=1; then
    result=1
  fi
fi
if [ "$grid" -eq 1 ]; then
  if [ -z "$assets" ] || [ -z "$model" ]; then
    printf 'Grid needs both --model and --assets (see tools/voice-eval.md)\n' >&2
    exit 2
  fi
  cargo test --manifest-path app/Cargo.toml --release --locked -p atorie-voice --lib emotion::evaluation::grid_experiment -- --ignored --nocapture --test-threads=1
fi

exit "$result"
