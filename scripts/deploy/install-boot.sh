#!/data/data/com.termux/files/usr/bin/bash
# Called over existing authenticated SSH, no passwords or keys managed here.
set -euo pipefail
umask 077
root=$(realpath "$1")
mkdir -p "$HOME/.termux/boot"
boot="$HOME/.termux/boot/meowwave-deploy"
tmp=$(mktemp "$HOME/.termux/boot/.meowwave-deploy.XXXXXX")
trap 'rm -f "$tmp"' EXIT
{
    printf '%s\n' '#!/data/data/com.termux/files/usr/bin/bash'
    printf '%s\n' 'command -v termux-wake-lock >/dev/null && termux-wake-lock || true'
    printf '%s\n' 'command -v sshd >/dev/null && sshd || true'
    printf 'if [[ -f %q ]] && [[ $(wc -c < %q) -gt 5242880 ]]; then mv %q %q; fi\n' \
        "$root/logs/boot.log" "$root/logs/boot.log" "$root/logs/boot.log" "$root/logs/boot.log.1"
    printf 'exec python3 %q --root %q boot >> %q 2>&1\n' \
        "$root/control/remote.py" "$root" "$root/logs/boot.log"
} > "$tmp"
chmod 700 "$tmp"
if [[ -e "$boot" ]]; then
    cmp -s "$tmp" "$boot" || { echo "Different boot launcher already exists; inspect it first."; exit 1; }
else
    mv "$tmp" "$boot"
fi
