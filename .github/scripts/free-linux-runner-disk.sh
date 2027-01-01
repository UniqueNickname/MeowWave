#!/usr/bin/env bash
# Only used on disposable GitHub-hosted Linux runners. Both native jobs
# install their pinned tools themselves and do not use these SDKs.
set -euo pipefail

if [[ "${GITHUB_ACTIONS:-}" != true || "${RUNNER_ENVIRONMENT:-}" != github-hosted || "${RUNNER_OS:-}" != Linux ]]; then
  echo "This cleanup is only for GitHub-hosted Linux runners." >&2
  exit 1
fi

df -h "$GITHUB_WORKSPACE"
for path in /usr/share/dotnet /opt/ghc /usr/local/.ghcup /usr/local/lib/android /opt/hostedtoolcache/CodeQL; do
  if [[ -d "$path" ]]; then
    echo "Removing unused preinstalled SDK: $path"
    sudo rm -rf -- "$path"
  fi
done
df -h "$GITHUB_WORKSPACE"
free -h
