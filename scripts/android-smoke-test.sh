#!/usr/bin/env bash
# Actual installation/launch on an API 29 emulator, not a browser fixture.
set -euo pipefail
sdk="${ANDROID_HOME:?ANDROID_HOME is required}"
adb="$sdk/platform-tools/adb"
avd=meowwave-ci-api29
root=apps/client/src-tauri/gen/android/app/build/outputs/apk
apk=""
while IFS= read -r -d '' candidate; do
  info=$("$sdk/build-tools/36.0.0/aapt" dump badging "$candidate")
  if grep -Fq "native-code: 'x86_64'" <<<"$info"; then
    apk="$candidate"
    break
  fi
done < <(find "$root" -name '*.apk' -print0)
[[ -n "$apk" ]]
echo no | "$sdk/cmdline-tools/latest/bin/avdmanager" create avd --force --name "$avd" --package "system-images;android-29;google_apis;x86_64"
"$sdk/emulator/emulator" -avd "$avd" -no-window -no-audio -no-snapshot -gpu swiftshader_indirect > /tmp/meowwave-emulator.log 2>&1 &
emu=$!
trap 'kill "$emu" 2>/dev/null || true' EXIT
timeout 240 "$adb" wait-for-device
for _ in $(seq 1 60); do
  [[ "$("$adb" shell getprop sys.boot_completed | tr -d "\r")" == 1 ]] && break
  sleep 4
done
[[ "$("$adb" shell getprop sys.boot_completed | tr -d "\r")" == 1 ]]
[[ "$("$adb" shell getprop ro.build.version.sdk | tr -d "\r")" == 29 ]]
"$adb" shell input keyevent 82
"$adb" install -r "$apk"
"$adb" logcat -c
"$adb" shell am start -W -n app.meowwave.client/.MainActivity
ready=0
for _ in $(seq 1 20); do
  "$adb" shell uiautomator dump /sdcard/meowwave-window.xml >/dev/null 2>&1 || true
  xml=$("$adb" shell cat /sdcard/meowwave-window.xml 2>/dev/null || true)
  if [[ "$xml" == *"Native client started."* ]]; then ready=1; break; fi
  sleep 3
done
"$adb" logcat -d -s MeowWaveRuntime AndroidRuntime
[[ "$ready" == 1 ]]
"$adb" shell pidof app.meowwave.client
