#!/usr/bin/env bash
set -u

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
app_dir="$repo_root/app"
tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/mole-check.XXXXXX")"
children=""

cleanup() {
  rm -rf "$tmp_dir"
}

stop_children() {
  trap - INT TERM
  children="$children $(jobs -pr)"
  for pid in $children; do
    kill -TERM -- "-$pid" 2>/dev/null || :
  done
  for pid in $children; do
    wait "$pid" 2>/dev/null || :
  done
  for pid in $children; do
    attempts=0
    while kill -0 -- "-$pid" 2>/dev/null && [ "$attempts" -lt 30 ]; do
      attempts=$((attempts + 1))
      sleep 0.1
    done
    if kill -0 -- "-$pid" 2>/dev/null; then
      kill -KILL -- "-$pid" 2>/dev/null || :
      attempts=0
      while kill -0 -- "-$pid" 2>/dev/null && [ "$attempts" -lt 30 ]; do
        attempts=$((attempts + 1))
        sleep 0.1
      done
    fi
  done
  cleanup
  exit 130
}
trap stop_children INT TERM

if command -v getconf >/dev/null 2>&1; then
  cores="$(getconf _NPROCESSORS_ONLN 2>/dev/null || printf '1')"
elif command -v sysctl >/dev/null 2>&1; then
  cores="$(sysctl -n hw.ncpu 2>/dev/null || printf '1')"
else
  cores=1
fi
case "$cores" in
  ''|*[!0-9]*) cores=1 ;;
esac
[ "$cores" -gt 0 ] || cores=1
cargo_jobs=$((cores / 2))
[ "$cargo_jobs" -gt 0 ] || cargo_jobs=1

run_part() {
  name="$1"
  shift
  output="$tmp_dir/$name.out"
  status="$tmp_dir/$name.status"
  started="$(date +%s)"
  if ( "$@" ) >"$output" 2>&1; then
    result=0
  else
    result=$?
  fi
  ended="$(date +%s)"
  printf '%s %s %s\n' "$result" "$((ended - started))" "$name" >"$status"
}

check_format() {
  cd "$app_dir" && cargo fmt --all -- --check
}

check_rust() {
  cd "$app_dir" || return
  cargo clippy --workspace --all-targets --locked --jobs "$cargo_jobs" -- -D warnings || return
  cargo test --workspace --locked --jobs "$cargo_jobs"
}

check_windows() {
  cd "$app_dir" && CARGO_TARGET_DIR="$app_dir/target/windows" cargo build --workspace --release --target x86_64-pc-windows-gnu --locked --jobs "$cargo_jobs"
}

check_node() {
  cd "$repo_root" || return
  node --check tools/mock-server.mjs || return
  node --check tools/shots.mjs || return
  node --check tests/overlay.test.mjs || return
  node --test tests/*.test.mjs
}

set -m
run_part format check_format &
children="$children $!"
run_part rust check_rust &
children="$children $!"
run_part windows check_windows &
children="$children $!"
run_part node check_node &
children="$children $!"
set +m

failed=0
for pid in $children; do
  wait "$pid" || failed=1
done

for name in format rust windows node; do
  read -r result seconds _ <"$tmp_dir/$name.status"
  if [ "$result" -eq 0 ]; then
    printf '%s: PASS (%ss)\n' "$name" "$seconds"
  else
    printf '%s: FAIL (exit %s, %ss)\n' "$name" "$result" "$seconds"
    cat "$tmp_dir/$name.out"
    failed=1
  fi
done

cleanup
exit "$failed"
