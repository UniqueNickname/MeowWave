#!/usr/bin/env bash
# Run inside Linux/WSL. No system configuration changes; persistent user cache.
set -euo pipefail
cache=${MEOWWAVE_DEPLOY_CACHE:-$HOME/.cache/meowwave-deploy}
mkdir -p "$cache"
cache=$(cd "$cache" && pwd)
# Use a private toolchain when requested; otherwise a normal WSL rustup installation.
export PATH="$HOME/.cargo/bin:$PATH"
version=${MEOWWAVE_RUST_VERSION:-1.100.1}
target=aarch64-unknown-linux-gnu
if ! command -v rustup >/dev/null; then
    echo 'Install Rust via https://rustup.rs/ inside WSL first.' >&2
    exit 1
fi
if ! rustup run "$version" rustc --version >/dev/null 2>&1; then
    rustup toolchain install "$version" --profile minimal
fi
if ! rustup target list --installed --toolchain "$version" | grep -Fxq "$target"; then
    rustup target add --toolchain "$version" "$target"
fi
# GNU option preserves the Cortex-A53 erratum fix on older ARM64 CPUs.
if [[ ${MEOWWAVE_DEPLOY_COMPILER:-zig} == gnu ]]; then
    export CARGO_TARGET_DIR="$cache/target"
    export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
    export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc
    export CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++
    export AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar
    export CARGO_PROFILE_RELEASE_STRIP=symbols
    cargo +"$version" build --locked --release --target "$target" "$@"
    exit
fi
# An explicit compiler baseline for Debian proot (bookworm or newer).
if [[ ! -x "$cache/venv/bin/python" ]]; then python3 -m venv "$cache/venv"; fi
"$cache/venv/bin/python" -m pip install --disable-pip-version-check 'ziglang==0.15.2' 'cmake==4.5.1' 'ninja==1.13.2'
mkdir -p "$cache/bin"
for tool in cc c++ ar; do
    cat > "$cache/bin/aarch64-$tool" <<'WRAPPER'
#!/usr/bin/env bash
set -euo pipefail
python=$(dirname "$0")/../venv/bin/python
tool=${0##*aarch64-}
if [[ $tool == ar ]]; then exec "$python" -m ziglang ar "$@"; fi
# cc-rs detects Clang and supplies Rust's target triple, which Zig does not
# accept. Retain the explicitly selected glibc ABI instead.
args=()
for arg in "$@"; do
    case "$arg" in
        --target=aarch64-unknown-linux-gnu) ;;
        # Zig's ELF linker does not implement this GNU ld option. The selected
        # phone baseline is Cortex-A55/A76, not affected Cortex-A53 silicon.
        -Wl,--fix-cortex-a53-843419) ;;
        *) args+=("$arg") ;;
    esac
done
exec "$python" -m ziglang "$tool" -target aarch64-linux-gnu.2.34 "${args[@]}"
WRAPPER
    chmod 700 "$cache/bin/aarch64-$tool"
done
export PATH="$cache/venv/bin:$PATH"
export ZIG_GLOBAL_CACHE_DIR="$cache/zig-cache"
export CARGO_TARGET_DIR="$cache/target"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$cache/bin/aarch64-cc"
export CC_aarch64_unknown_linux_gnu="$cache/bin/aarch64-cc"
export CXX_aarch64_unknown_linux_gnu="$cache/bin/aarch64-c++"
export AR_aarch64_unknown_linux_gnu="$cache/bin/aarch64-ar"
export CARGO_PROFILE_RELEASE_STRIP=symbols
cargo +"$version" build --locked --release --target "$target" "$@"
