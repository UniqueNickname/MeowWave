#!/usr/bin/env bash
set -euo pipefail

cargo "+$RUST_VERSION" build --locked -p meowwave-server -p meowwave-storage --features meowwave-server/offline-fixtures

# These checks only need the already-built Server and Storage executables.
python3 -B scripts/storage/smoke-external-worker.py &
with_logs=$!
python3 -B scripts/storage/smoke-external-worker.py --without-search-logs &
without_logs=$!
status=0
wait_for_smoke() {
  wait "$with_logs" || status=$?
  wait "$without_logs" || status=$?
}

# Clippy and sqlite-probe can use the runner while the smoke tests wait for
# background jobs. Never clean executables that the tests may still start.
cargo "+$RUST_VERSION" clippy --locked --workspace --all-targets -- -D warnings || status=$?
available=$(df -Pk "$GITHUB_WORKSPACE" | awk 'NR == 2 {print $4}')
if (( available < 4 * 1024 * 1024 )); then
  wait_for_smoke
  cargo "+$RUST_VERSION" clean -p meowwave-server -p meowwave-storage -p meowwave-native-music
fi
cargo "+$RUST_VERSION" run --locked --bin sqlite-probe -- target/ci.sqlite || status=$?
if (( available >= 4 * 1024 * 1024 )); then
  wait_for_smoke
fi
exit "$status"
