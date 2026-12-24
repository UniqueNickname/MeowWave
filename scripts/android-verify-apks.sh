#!/usr/bin/env bash
# Verify packaged ABI, min/targetSdk and signing, never infer from filenames.
set -euo pipefail
root=apps/client/src-tauri/gen/android/app/build/outputs/apk
tools="${ANDROID_HOME:?ANDROID_HOME is required}/build-tools/36.0.0"
phone=0
emulator=0
while IFS= read -r -d '' apk; do
  "$tools/apksigner" verify --verbose "$apk"
  info=$("$tools/aapt" dump badging "$apk")
  grep -F "package: name='app.meowwave.client'" <<<"$info"
  grep -Fx "sdkVersion:'29'" <<<"$info"
  grep -Fx "targetSdkVersion:'36'" <<<"$info"
  if grep -F "native-code: 'arm64-v8a'" <<<"$info"; then phone=1; fi
  if grep -F "native-code: 'x86_64'" <<<"$info"; then emulator=1; fi
done < <(find "$root" -name '*.apk' -print0)
(( phone == 1 && emulator == 1 ))
