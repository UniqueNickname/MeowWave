#!/usr/bin/env bash
set -euo pipefail

readonly script="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/refresh-graphify-main.sh"
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
mkdir "$root/bin"
cat > "$root/bin/graphify" <<'GRAPHIFY'
#!/usr/bin/env bash
set -euo pipefail
[[ "$*" == 'update .' ]]
[[ -z ${GH_TOKEN:-} ]]
printf '.\n' >> "$FIXTURE/count"
git rev-parse HEAD > graphify-out/input.txt
case "$MODE" in
  race-once)
    [[ $(wc -l < "$FIXTURE/count") == 1 ]] || exit 0
    ;;
  race-three) ;;
  no-change)
    git restore -- graphify-out/input.txt
    exit 0
    ;;
  fetch-fails)
    git restore -- graphify-out/input.txt
    mv "$FIXTURE/remote" "$FIXTURE/remote-unavailable"
    exit 0
    ;;
  permission) exit 0 ;;
  *) exit 2 ;;
esac
git -C "$FIXTURE/writer" commit -qm 'feat: advance source while generating' --allow-empty
git -C "$FIXTURE/writer" push -q origin main
GRAPHIFY
chmod +x "$root/bin/graphify"

setup() {
  export FIXTURE="$root/$1" MODE="$1"
  mkdir "$FIXTURE"
  git init --bare --initial-branch=main -q "$FIXTURE/remote"
  git clone -q "$FIXTURE/remote" "$FIXTURE/writer" 2>/dev/null
  git -C "$FIXTURE/writer" config user.name 'Fixture'
  git -C "$FIXTURE/writer" config user.email 'fixture@example.invalid'
  mkdir "$FIXTURE/writer/graphify-out"
  echo old > "$FIXTURE/writer/graphify-out/input.txt"
  git -C "$FIXTURE/writer" add graphify-out
  git -C "$FIXTURE/writer" commit -qm 'test: initial tree'
  git -C "$FIXTURE/writer" push -q origin main
  git clone --depth 1 -q "file://$FIXTURE/remote" "$FIXTURE/runner"
}

run_refresh() {
  (cd "$FIXTURE/runner"; env -u GH_TOKEN PATH="$root/bin:$PATH" bash "$script") > "$FIXTURE/log" 2>&1
}

tip() {
  git --git-dir="$FIXTURE/remote" rev-parse refs/heads/main
}

setup race-once
if ! run_refresh; then cat "$FIXTURE/log"; exit 1; fi
[[ $(wc -l < "$FIXTURE/count") == 2 ]]
tip=$(tip)
source=$(git -C "$FIXTURE/writer" rev-parse HEAD)
[[ $(git --git-dir="$FIXTURE/remote" rev-parse "$tip^") == "$source" ]]
[[ $(git --git-dir="$FIXTURE/remote" show "$tip:graphify-out/input.txt") == "$source" ]]
[[ $(git --git-dir="$FIXTURE/remote" diff --name-only "$source" "$tip") == graphify-out/input.txt ]]
grep -q 'discard the unpublished graph' "$FIXTURE/log"

setup no-change
before=$(tip)
run_refresh
[[ $(tip) == "$before" ]]
[[ $(wc -l < "$FIXTURE/count") == 1 ]]
grep -q 'Graph already current' "$FIXTURE/log"

setup race-three
if run_refresh; then cat "$FIXTURE/log"; exit 1; fi
[[ $(wc -l < "$FIXTURE/count") == 3 ]]
[[ $(tip) == "$(git -C "$FIXTURE/writer" rev-parse HEAD)" ]]
grep -q 'exhausted 3 attempts' "$FIXTURE/log"

setup permission
before=$(tip)
printf '#!/bin/sh\necho "permission denied by fixture" >&2\nexit 1\n' > "$FIXTURE/remote/hooks/pre-receive"
chmod +x "$FIXTURE/remote/hooks/pre-receive"
if run_refresh; then cat "$FIXTURE/log"; exit 1; fi
[[ $(tip) == "$before" ]]
[[ $(wc -l < "$FIXTURE/count") == 1 ]]
grep -q 'permission denied by fixture' "$FIXTURE/log"

setup fetch-fails
if run_refresh; then cat "$FIXTURE/log"; exit 1; fi
[[ $(wc -l < "$FIXTURE/count") == 1 ]]
! grep -q 'Graph already current' "$FIXTURE/log"

echo 'Graphify refresh: race retry, no-op, bounded exhaustion, push denial and fetch failure passed'
