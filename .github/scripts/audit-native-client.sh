#!/usr/bin/env bash
set -euo pipefail

# Cargo.lock resolves every platform, including impossible combinations of cfgs.
# RUSTSEC-2026-0724 affects zbus (D-Bus). The Windows-only single-instance
# plugin declares zbus only for Linux. Its current upstream version still
# requires zbus 5; do not suppress this advisory if zbus becomes reachable.
# Include the CI host, all shipped targets, all features and dev/build edges.
# Remove this exception when upstream no longer locks an affected zbus.
cargo_cmd=(cargo "+${1:-1.100.1}")
manifest=apps/client/src-tauri/Cargo.toml
options=()
reachable=false
for target in x86_64-pc-windows-msvc aarch64-linux-android x86_64-linux-android x86_64-unknown-linux-gnu; do
  tree=$("${cargo_cmd[@]}" tree --locked --manifest-path "$manifest" \
    --all-features --target "$target" --edges normal,build,dev --prefix none --format '{p}')
  # Refuse to treat an empty/malformed dependency graph as evidence of absence.
  if ! grep -Eq '^meowwave-client v' <<< "$tree"; then
    echo "Cannot verify client dependency graph for $target" >&2
    exit 1
  fi
  if grep -Eq '^zbus v' <<< "$tree"; then
    reachable=true
  fi
done
if [[ "$reachable" == false ]]; then
  echo 'RUSTSEC-2026-0724: zbus absent from all verified client target graphs; auditing all other advisories.'
  options=(--ignore RUSTSEC-2026-0724)
fi
"${cargo_cmd[@]}" audit --file apps/client/src-tauri/Cargo.lock "${options[@]}"
