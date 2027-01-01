#!/usr/bin/env bash
set -euo pipefail
[[ "$1" == build || "$1" == emulator ]] || exit 2
# Some ubuntu runner images no longer include the Android SDK or sdkmanager.
sdk="$RUNNER_TEMP/meowwave-android-sdk"
archive="$RUNNER_TEMP/android-commandline-tools.zip"
mkdir -p "$sdk/cmdline-tools"
curl --fail --location --retry 3 https://dl.google.com/android/repository/commandlinetools-linux-13114758_latest.zip --output "$archive"
echo "7ec965280a073311c339e571cd5de778b9975026cfcbe79f2b1cdcb1e15317ee  $archive" | sha256sum --check
unzip -q "$archive" -d "$sdk/cmdline-tools"
mv "$sdk/cmdline-tools/cmdline-tools" "$sdk/cmdline-tools/latest"
rm "$archive"
export ANDROID_HOME="$sdk" ANDROID_SDK_ROOT="$sdk"
manager="$sdk/cmdline-tools/latest/bin/sdkmanager"
# sdkmanager exits after the final answer; yes may receive SIGPIPE.
set +o pipefail
yes | "$manager" --sdk_root="$sdk" --licenses
set -o pipefail
"$manager" --sdk_root="$sdk" --install "platforms;android-36" "build-tools;36.0.0" "platform-tools"
echo "ANDROID_HOME=$sdk" >> "$GITHUB_ENV"
echo "ANDROID_SDK_ROOT=$sdk" >> "$GITHUB_ENV"
echo "$sdk/cmdline-tools/latest/bin" >> "$GITHUB_PATH"
echo "$sdk/platform-tools" >> "$GITHUB_PATH"
if [[ "$1" == build ]]; then
  "$manager" --sdk_root="$sdk" --install "ndk;28.2.13676358"
  echo "NDK_HOME=$sdk/ndk/28.2.13676358" >> "$GITHUB_ENV"
  rustup toolchain install "$RUST_VERSION" --profile minimal
  rustup target add --toolchain "$RUST_VERSION" aarch64-linux-android x86_64-linux-android
fi
