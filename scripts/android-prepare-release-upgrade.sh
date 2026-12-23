#!/usr/bin/env bash
# Release artifacts never use a user's signing key in CI. The non-debug APK
# and debug/instrumentation APKs installed on the API29 emulator use one
# fresh CI-only signer. This avoids assumptions about Gradle's keystore path.
set -euo pipefail
root=apps/client/src-tauri/gen/android/app/build/outputs/apk
tools="${ANDROID_HOME:?ANDROID_HOME is required}/build-tools/36.0.0"
out="${RUNNER_TEMP:?RUNNER_TEMP is required}/meowwave-release"
mkdir -p "$out"
phone=""
emu=""
debug=""
instrumentation=""
while IFS= read -r -d '' apk; do
  info=$("$tools/aapt" dump badging "$apk")
  # Locate the actual separately installed harness by its package.
  if grep -Fq "package: name='app.meowwave.client.test'" <<<"$info"; then
    [[ -z "$instrumentation" ]] || { echo "Ambiguous instrumentation APK" >&2; exit 1; }
    instrumentation="$apk"
    continue
  fi
  grep -Fq "package: name='app.meowwave.client'" <<<"$info" || continue
  if grep -Fq "native-code: 'x86_64'" <<<"$info"; then
    case "$apk" in
      */release/*) [[ -z "$emu" ]] || { echo "Ambiguous x86_64 release APK" >&2; exit 1; }; emu="$apk";;
      */debug/*) [[ -z "$debug" ]] || { echo "Ambiguous x86_64 debug APK" >&2; exit 1; }; debug="$apk";;
    esac
  elif grep -Fq "native-code: 'arm64-v8a'" <<<"$info" && [[ "$apk" == */release/* ]]; then
    [[ -z "$phone" ]] || { echo "Ambiguous ARM64 release APK" >&2; exit 1; }
    phone="$apk"
  fi
done < <(find "$root" -name '*.apk' -print0)
[[ -n "$phone" && -n "$emu" && -n "$debug" && -n "$instrumentation" ]]
for apk in "$phone" "$emu"; do
  info=$("$tools/aapt" dump badging "$apk")
  grep -F "package: name='app.meowwave.client'" <<<"$info"
  grep -Fx "sdkVersion:'29'" <<<"$info"
  grep -Fx "targetSdkVersion:'36'" <<<"$info"
  if grep -Fq 'application-debuggable' <<<"$info"; then
    echo "Release APK is debuggable" >&2; exit 1
  fi
  manifest=$("$tools/aapt" dump xmltree "$apk" AndroidManifest.xml)
  grep -E 'usesCleartextTraffic.*0x0($|[[:space:]])' <<<"$manifest"
  "$tools/zipalign" -c -P 16 4 "$apk"
done
cp "$phone" "$out/phone-candidate.apk"
# Only the three emulator inputs are re-signed. The downloadable Gradle debug
# APKs and unsigned ARM64 release candidate are unchanged.
key_dir=$(mktemp -d "${RUNNER_TEMP}/meowwave-ci-key.XXXXXX")
trap 'rm -rf "$key_dir"' EXIT
export MEOWWAVE_CI_KEY_PASSWORD
MEOWWAVE_CI_KEY_PASSWORD=$(openssl rand -hex 24)
keytool -genkeypair -keystore "$key_dir/emulator.p12" -storetype PKCS12 \
  -storepass:env MEOWWAVE_CI_KEY_PASSWORD -alias meowwave-ci \
  -keyalg RSA -keysize 2048 -validity 2 -dname "CN=MeowWave CI emulator upgrade"
sign() {
  "$tools/apksigner" sign --ks "$key_dir/emulator.p12" \
    --ks-key-alias meowwave-ci --ks-pass env:MEOWWAVE_CI_KEY_PASSWORD \
    --key-pass env:MEOWWAVE_CI_KEY_PASSWORD --out "$2" "$1"
}
sign "$debug" "$out/emulator-debug.apk"
sign "$instrumentation" "$out/emulator-instrumentation.apk"
sign "$emu" "$out/emulator-upgrade.apk"
cert() {
  "$tools/apksigner" verify --verbose --print-certs "$1" | sed -n 's/^Signer #1 certificate SHA-256 digest: //p'
}
debug_cert=$(cert "$out/emulator-debug.apk")
test_cert=$(cert "$out/emulator-instrumentation.apk")
upgrade_cert=$(cert "$out/emulator-upgrade.apk")
[[ -n "$debug_cert" && "$debug_cert" = "$test_cert" && "$debug_cert" = "$upgrade_cert" ]]
unset MEOWWAVE_CI_KEY_PASSWORD
echo "Verified non-debug API29/36 release manifests, signed all three emulator inputs with one ephemeral certificate."
