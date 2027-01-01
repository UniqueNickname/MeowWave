#!/usr/bin/env bash
set -euo pipefail

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export AUDIT_LOG="$work/audit-args"
cat > "$work/cargo" <<'MOCK'
#!/usr/bin/env bash
set -eu
if [[ "$2" == tree ]]; then
  if [[ "$MOCK_MODE" == failed ]]; then exit 7; fi
  if [[ "$MOCK_MODE" == malformed ]]; then exit 0; fi
  echo 'meowwave-client v0.1.0'
  if [[ "$MOCK_MODE" == reachable && " $* " == *' aarch64-linux-android '* ]]; then
    echo 'zbus v5.19.0'
  fi
else
  printf '%s\n' "$*" > "$AUDIT_LOG"
fi
MOCK
chmod +x "$work/cargo"
export PATH="$work:$PATH"
script=.github/scripts/audit-native-client.sh
for mode in absent reachable; do
  MOCK_MODE="$mode" bash "$script" stable
  grep -Fxq -- '+stable audit --file apps/client/src-tauri/Cargo.lock' "$AUDIT_LOG"
  rm "$AUDIT_LOG"
done
for mode in malformed failed; do
  if MOCK_MODE="$mode" bash "$script"; then exit 1; fi
  if [[ -e "$AUDIT_LOG" ]]; then exit 1; fi
done
echo 'Native audit guard: absent, reachable, malformed and unavailable graphs passed.'
