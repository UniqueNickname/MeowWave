#!/data/data/com.termux/files/usr/bin/bash
# Install a Termux:Boot launcher; no secrets are stored in the script.
set -euo pipefail
if [[ $# -ne 2 && $# -ne 5 ]]; then
  echo 'Usage: bash install-termux.sh BINARY ROOT [BUDGET_BYTES RESERVE_BYTES LOOPBACK_ADDRESS]' >&2
  exit 2
fi
binary=$(realpath "$1")
root=$(realpath "$2")
budget=${3:-80000000000}
reserve=${4:-5000000000}
listen=${5:-127.0.0.1:8788}
[[ -x "$binary" && -d "$root" && -f "$root/node-credential.json" ]] || {
  echo 'Executable, private root and pairing are required.' >&2
  exit 1
}
[[ "$budget" =~ ^[1-9][0-9]*$ && "$reserve" =~ ^[0-9]+$ && "$listen" =~ ^127\.0\.0\.1:[0-9]{1,5}$ ]] || exit 2
umask 077
mkdir -p "$HOME/.termux/boot"
launcher="$HOME/.termux/boot/meowwave-storage"
if [[ -e "$launcher" || -L "$launcher" ]]; then
  echo 'Existing launcher; remove it explicitly before reinstalling.' >&2
  exit 1
fi
{
  printf '%s\n' '#!/data/data/com.termux/files/usr/bin/bash'
  printf '%s\n' 'set -u' 'command -v termux-wake-lock >/dev/null && termux-wake-lock'
  printf 'exec %q serve %q %q %q %q\n' "$binary" "$root" "$budget" "$reserve" "$listen"
} > "$launcher"
chmod 700 "$launcher"
printf 'Installed %s. Open Termux:Boot once and test a reboot.\n' "$launcher"
