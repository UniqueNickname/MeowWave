#!/usr/bin/env bash
# Release artifacts never use a user's signing key in CI. The non-debug APK
# installed on the API29 emulator is re-signed only with this runner's debug key.
set -euo pipefail
root=apps/client/src-tauri/gen/android/app/build/outputs/apk
tools="${ANDROID_HOME:?ANDROID_HOME is required}/build-tools/36.0.0"
out="${RUNNER_TEMP:?RUNNER_TEMP is required}/meowwave-release"
mkdir -p "$out"
phone=""
emu=""
debug=""
while IFS= read -r -d '' apk; do
  info=$("$tools/aapt" dump badging "$apk")
  # Do not mistake the separately installed instrumentation APK for the app.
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
[[ -n "$phone" && -n "$emu" && -n "$debug" ]]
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
# Gradle's normal runner-local debug signer must match the installed debug APK.
# Verify the actual certificate, not a filename or keystore assumption.
"$tools/apksigner" sign --ks "$HOME/.android/debug.keystore" \
  --ks-key-alias androiddebugkey --ks-pass pass:android --key-pass pass:android \
  --out "$out/emulator-upgrade.apk" "$emu"
cert() {
  "$tools/apksigner" verify --verbose --print-certs "$1" | sed -n 's/^Signer #1 certificate SHA-256 digest: //p'
}
debug_cert=$(cert "$debug")
upgrade_cert=$(cert "$out/emulator-upgrade.apk")
[[ -n "$debug_cert" && "$debug_cert" = "$upgrade_cert" ]]
echo "Verified non-debug API29/36 release manifests, signed same-certificate emulator upgrade."
