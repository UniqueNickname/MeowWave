#!/data/data/com.termux/files/usr/bin/bash
# Called only by deploy init on the connected phone, not by build.
set -euo pipefail
[[ -n ${PREFIX:-} && $(uname -m) == aarch64 ]] || {
    echo 'ARM64 Termux required; for Linux testing use runtime=linux manually.' >&2
    exit 1
}
pkg install -y proot-distro python openssh rsync util-linux
if ! proot-distro login debian -- /bin/true; then
    proot-distro install debian:bookworm --name debian
fi
proot-distro login debian -- /usr/bin/apt-get update
proot-distro login debian -- /usr/bin/env DEBIAN_FRONTEND=noninteractive \
    /usr/bin/apt-get install -y python3 ca-certificates ffmpeg yt-dlp libgcc-s1
proot-distro login debian -- /usr/bin/getconf GNU_LIBC_VERSION
