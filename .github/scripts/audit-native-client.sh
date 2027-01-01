#!/usr/bin/env bash
set -euo pipefail

# Verify the locked dependency graph for each target, then audit the entire lockfile.
cargo_cmd=(cargo "+${1:-1.100.1}")
manifest=apps/client/src-tauri/Cargo.toml
for target in x86_64-pc-windows-msvc aarch64-linux-android x86_64-linux-android x86_64-unknown-linux-gnu; do
  tree=$("${cargo_cmd[@]}" tree --locked --manifest-path "$manifest" \
    --all-features --target "$target" --edges normal,build,dev --prefix none --format '{p}')
  if ! grep -Eq '^meowwave-client v' <<< "$tree"; then
    echo "Cannot verify client dependency graph for $target" >&2
    exit 1
  fi
done
"${cargo_cmd[@]}" audit --file apps/client/src-tauri/Cargo.lock
