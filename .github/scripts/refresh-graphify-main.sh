#!/usr/bin/env bash
set -euo pipefail

readonly ref=refs/heads/main
readonly max_attempts=3

# The Actions checkout is disposable. Never reset a developer's staged work.
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  echo "Graphify refresh requires a clean checkout" >&2
  exit 1
fi

auth=
if [[ -n ${GH_TOKEN:-} ]]; then
  auth=$(printf 'x-access-token:%s' "$GH_TOKEN" | base64 -w0)
  echo "::add-mask::$auth"
fi

remote_git() {
  if [[ -n "$auth" ]]; then
    git -c http.extraheader="AUTHORIZATION: basic $auth" "$@"
  else
    git "$@"
  fi
}

fetch_main() {
  remote_git fetch --no-tags origin "$ref" >&2 || return 1
  git rev-parse --verify FETCH_HEAD
}

publish_graph() {
  local attempt base current result
  for (( attempt=1; attempt<=max_attempts; attempt++ )); do
    base=$(fetch_main) || return 1
    git switch --detach "$base"
    echo "Refresh Graphify on $base (attempt $attempt/$max_attempts)"
    env -u GH_TOKEN graphify update .
    # Never publish unrelated tracked changes, or untracked cache/artifact files.
    git diff --exit-code HEAD -- . ':(exclude)graphify-out'
    git add -u -- graphify-out
    if git diff --cached --quiet; then
      current=$(fetch_main) || return 1
      if [[ "$current" == "$base" ]]; then
        echo "Graph already current"
        return 0
      fi
      echo "main advanced during the no-change check; rebuilding from the new tip"
      continue
    fi
    git -c user.name='github-actions[bot]' \
      -c user.email='41898282+github-actions[bot]@users.noreply.github.com' \
      commit -m "chore(graphify): refresh main knowledge graph"

    if result=$(LC_ALL=C remote_git push --porcelain origin "HEAD:$ref" 2>&1); then
      printf '%s\n' "$result"
      return 0
    fi
    printf '%s\n' "$result" >&2
    # Only a fast-forward rejection can be retried. Leave ACL, hook, auth
    # and transport failures visible instead of reclassifying them as races.
    if [[ "$result" != *$'\t[rejected] (fetch first)'* && "$result" != *$'\t[rejected] (non-fast-forward)'* ]]; then
      return 1
    fi
    current=$(fetch_main) || return 1
    if [[ "$current" == "$base" ]]; then
      echo "Push was rejected without a new main tip" >&2
      return 1
    fi
    echo "main advanced to $current; discard the unpublished graph and regenerate"
  done
  echo "main kept changing; Graphify refresh exhausted $max_attempts attempts" >&2
  return 1
}

publish_graph
