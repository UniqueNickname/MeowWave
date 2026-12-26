#!/usr/bin/env bash
# Explicitly invoked on the Windows workstation's Linux distribution.
set -euo pipefail
if ! command -v apt-get >/dev/null; then
    echo 'Use Debian 12+ or Ubuntu 24.04+ in WSL, with apt.' >&2
    exit 1
fi
apt=(apt-get)
if [[ $EUID -ne 0 ]]; then apt=(sudo apt-get); fi
"${apt[@]}" update
"${apt[@]}" install -y build-essential curl ca-certificates git python3 python3-venv openssh-client rsync
if ! command -v rustup >/dev/null && [[ ! -x "$HOME/.cargo/bin/rustup" ]]; then
    curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.100.1
fi
echo 'Ready. Run meowwave.cmd deploy build from the project directory.'
