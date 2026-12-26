#!/usr/bin/env bash
# Actual installation/launch on an API 29 emulator, not a browser fixture.
set -euo pipefail
sdk="${ANDROID_HOME:?ANDROID_HOME is required}"
adb="$sdk/platform-tools/adb"
avd=meowwave-ci-api29
release="${RUNNER_TEMP:?RUNNER_TEMP is required}/meowwave-release"
apk="$release/emulator-debug.apk"
test_apk="$release/emulator-instrumentation.apk"
[[ -s "$apk" && -s "$test_apk" && -s "$release/emulator-upgrade.apk" ]]
# avdmanager and emulator must use the same explicit preferences/AVD
# directories. Hosted runners can have differing Java and native HOME paths.
test_root=$(mktemp -d "${RUNNER_TEMP:-/tmp}/meowwave-android-smoke.XXXXXX")
export ANDROID_USER_HOME="$test_root/preferences"
export ANDROID_EMULATOR_HOME="$ANDROID_USER_HOME"
export ANDROID_AVD_HOME="$ANDROID_USER_HOME/avd"
mkdir -p "$ANDROID_AVD_HOME"
emu=""
emulator_log="$test_root/emulator.log"
cleanup() {
  result=$?
  if (( result != 0 )); then
    echo "Android launch failed (exit $result); emulator diagnostics:"
    if [[ -f "$emulator_log" ]]; then tail -n 200 "$emulator_log"; fi
    "$adb" devices -l || true
    if [[ "${ANDROID_SERIAL:-}" == emulator-5554 ]]; then
      timeout 15 "$adb" logcat -d -s MeowWaveRuntime AndroidRuntime chromium art libc DEBUG || true
      timeout 15 "$adb" logcat -b crash -d || true
      # API 29 has no ApplicationExitInfo. Keep the system's actual kill/ANR
      # evidence and memory state, not just application-level logcat tags.
      timeout 15 "$adb" logcat -b events -d -s am_kill am_proc_died am_crash am_anr am_low_memory || true
      timeout 15 "$adb" logcat -b system -d -s ActivityManager ActivityTaskManager lmkd WindowManager || true
      timeout 10 "$adb" shell cat /proc/meminfo || true
      timeout 10 "$adb" shell dumpsys meminfo app.meowwave.client || true
      if timeout 20 "$adb" shell uiautomator dump /sdcard/meowwave-failure-window.xml >/dev/null 2>&1; then
        timeout 10 "$adb" shell cat /sdcard/meowwave-failure-window.xml || true
      fi
      mkdir -p "${RUNNER_TEMP:-/tmp}/meowwave-android-ui"
      while IFS= read -r name; do
        [[ "$name" == meowwave-ui-*.png ]] || continue
        timeout 10 "$adb" exec-out run-as app.meowwave.client cat "files/$name" > "${RUNNER_TEMP:-/tmp}/meowwave-android-ui/failure-$name" || true
      done < <(timeout 10 "$adb" shell run-as app.meowwave.client ls files | tr -d '\r' || true)
      timeout 10 "$adb" exec-out screencap -p > "${RUNNER_TEMP:-/tmp}/meowwave-android-ui/failure-current.png" || true
    fi
  fi
  if [[ -n "$emu" ]]; then
    kill "$emu" 2>/dev/null || true
    wait "$emu" 2>/dev/null || true
  fi
  rm -rf -- "$test_root"
  exit "$result"
}
trap cleanup EXIT
printf 'no\n' | "$sdk/cmdline-tools/latest/bin/avdmanager" create avd --force \
  --name "$avd" --path "$ANDROID_AVD_HOME/$avd.avd" \
  --package "system-images;android-29;google_apis;x86_64"
emulator="$sdk/emulator/emulator"
# Validate the actual generated profile and its registration before launching.
[[ -s "$ANDROID_AVD_HOME/$avd.ini" && -s "$ANDROID_AVD_HOME/$avd.avd/config.ini" ]] || {
  echo "AVD manager did not create the expected profile" >&2
  "$sdk/cmdline-tools/latest/bin/avdmanager" list avd
  exit 1
}
avds=$("$emulator" -list-avds)
grep -Fxq "$avd" <<<"$avds" || { echo "Emulator cannot find AVD: $avds" >&2; exit 1; }
"$emulator" -accel-check
# Start ADB first and address the emulator by a known serial, rather than
# waiting indefinitely for an arbitrary device.
"$adb" start-server
export ANDROID_SERIAL=emulator-5554
# Native projection, WebView and Media3 checks run on the same guest. Leave
# headroom for system services and the renderer after the instrumentation suite.
# This changes only the CI device, never app heap settings or test assertions.
free -m
"$emulator" -avd "$avd" -port 5554 -accel on -cores 2 -memory 4096 \
  -no-window -no-audio -no-snapshot -no-boot-anim -gpu swiftshader \
  -feature -Vulkan -camera-back none -camera-front none > "$emulator_log" 2>&1 &
emu=$!
# A cold boot may take several minutes. Detect emulator process failure
# immediately and check the actual boot property before installing the APK.
deadline=$((SECONDS + 600))
booted=0
while (( SECONDS < deadline )); do
  if ! kill -0 "$emu" 2>/dev/null; then
    echo "Emulator exited before Android completed booting" >&2
    exit 1
  fi
  if [[ "$(timeout 10 "$adb" shell getprop sys.boot_completed 2>/dev/null | tr -d "\r" || true)" == 1 ]]; then
    booted=1
    break
  fi
  sleep 5
done
[[ "$booted" == 1 ]] || { echo "Android boot timed out" >&2; exit 1; }
[[ "$("$adb" shell getprop ro.build.version.sdk | tr -d "\r")" == 29 ]]
# Wait for the package service as well; boot_completed can precede its availability.
timeout 60 "$adb" shell cmd package list packages >/dev/null
bash "$(dirname "${BASH_SOURCE[0]}")/android-emulator-runtime.sh" "$adb"
"$adb" shell input keyevent 82
"$adb" install -r "$apk"
"$adb" logcat -c
"$adb" shell am start -W -n app.meowwave.client/.MainActivity
assert_account_ready() {
  local ready=0 saw_scan=0 saw_vault=0 xml width height
  read -r width height < <("$adb" shell wm size | tail -1 | tr -d '\r' | sed -E 's/.* ([0-9]+)x([0-9]+)/\1 \2/')
  for _ in $(seq 1 20); do
    "$adb" shell rm -f /sdcard/meowwave-window.xml
    if ! "$adb" shell uiautomator dump /sdcard/meowwave-window.xml >/dev/null 2>&1; then
      sleep 3
      continue
    fi
    xml=$("$adb" shell cat /sdcard/meowwave-window.xml 2>/dev/null || true)
    if [[ "$xml" == *"Scan QR code"* ]]; then saw_scan=1; fi
    if [[ "$xml" == *"Native client started."* && "$xml" == *"Protected credentials ready"* ]]; then saw_vault=1; fi
    if [[ "$saw_scan" == 1 && "$saw_vault" == 1 ]]; then
      ready=1
      break
    fi
    # The login form can scroll on a short emulator viewport.
    if [[ "$saw_scan" == 1 && "$saw_vault" == 0 && "$width" =~ ^[0-9]+$ && "$height" =~ ^[0-9]+$ ]]; then
      "$adb" shell input swipe $((width / 2)) $((height * 3 / 4)) $((width / 2)) $((height / 4)) 400
    fi
    sleep 3
  done
  [[ "$ready" == 1 ]]
}
assert_account_ready
# Debug APK run-as may inspect only its own encrypted file. The native
# Keystore probe and persisted installation must survive process restart.
vault_hash() {
  local encrypted="$test_root/account.cipher"
  "$adb" exec-out run-as app.meowwave.client cat no_backup/account-v1.bin > "$encrypted" || return 1
  [[ -s "$encrypted" && "$(wc -c < "$encrypted")" -gt 29 ]] || return 1
  # The vault contains version + IV + ciphertext/tag, never plaintext JSON.
  [[ "$(od -An -tu1 -N1 "$encrypted" | tr -d '[:space:]')" == 1 ]] || return 1
  if grep -a '"installation"' "$encrypted" >/dev/null; then return 1; fi
  sha256sum "$encrypted" | cut -d' ' -f1
}
initial_hash=$(vault_hash)
[[ "${#initial_hash}" == 64 ]]
"$adb" shell am force-stop app.meowwave.client
"$adb" shell am start -W -n app.meowwave.client/.MainActivity
assert_account_ready
[[ "$(vault_hash)" == "$initial_hash" ]]
"$adb" logcat -d -s MeowWaveRuntime AndroidRuntime chromium
"$adb" shell pidof app.meowwave.client
# Real Android SQLite transactions, process-independent profile isolation and outbox.
"$adb" install -r "$test_apk"
# The WorkManager registration case starts real background work that can still
# read/publish the vault after cancellation. Do not mix it with the synthetic
# per-case ownership fixtures in the same process, or an unrelated signed-out
# vault read may revoke their owner halfway through a block write.
runner=app.meowwave.client.test/androidx.test.runner.AndroidJUnitRunner
# Verify the actual app ART runtime, not merely the configured system property.
"$adb" shell am force-stop app.meowwave.client
heap=$(timeout 120 "$adb" shell am instrument -w -e class app.meowwave.client.Api29EmulatorRuntimeTest "$runner")
printf '%s\n' "$heap"
grep -Fq 'OK (1 test)' <<<"$heap"
scheduler_case=app.meowwave.client.DownloadNativeTest#actualWorkManagerProfileRegistrationIsUniqueAndCancelable
"$adb" shell am force-stop app.meowwave.client
instrument=$(timeout 240 "$adb" shell am instrument -w \
  -e class app.meowwave.client.AccountProjectionTest,app.meowwave.client.PlaybackNativeTest,app.meowwave.client.DownloadNativeTest,app.meowwave.client.PersonalAssetsNativeTest \
  -e notClass "$scheduler_case" "$runner")
printf '%s\n' "$instrument"
# 23 non-scheduler cases, including durable per-device source preferences.
grep -Fq 'OK (23 tests)' <<<"$instrument"
# Run the real registration and cancellation test in its own fresh process.
"$adb" shell am force-stop app.meowwave.client
scheduler=$(timeout 240 "$adb" shell am instrument -w -e class "$scheduler_case" "$runner")
printf '%s\n' "$scheduler"
grep -Fq 'OK (1 test)' <<<"$scheduler"

# Native signed-in shell: use the actual UI on the API29 emulator, not a
# Chromium/IPC mock. Separate process also prevents fixture ownership races.
"$adb" shell am force-stop app.meowwave.client
"$adb" shell wm density 160
"$adb" shell wm size 390x844
echo "Native visual fixture: 390x844"
ui_status=0
ui=$(timeout 240 "$adb" shell am instrument -w -e class app.meowwave.client.AmbientNativeUiTest "$runner") || ui_status=$?
printf '%s\n' "$ui"
[[ "$ui_status" -eq 0 ]]
grep -Fq 'OK (1 test)' <<<"$ui"
ui_output="${RUNNER_TEMP:-/tmp}/meowwave-android-ui"
mkdir -p "$ui_output"
for screen in home library playlist radio-stations radio lyrics history statistics; do
  "$adb" exec-out run-as app.meowwave.client cat "files/meowwave-ui-$screen.png" > "$ui_output/390-$screen.png"
  [[ -s "$ui_output/390-$screen.png" ]]
done
"$adb" shell am force-stop app.meowwave.client
"$adb" shell wm size 320x640
echo "Native visual fixture: 320x640"
ui_status=0
ui=$(timeout 240 "$adb" shell am instrument -w -e class app.meowwave.client.AmbientNativeUiTest "$runner") || ui_status=$?
printf '%s\n' "$ui"
[[ "$ui_status" -eq 0 ]]
grep -Fq 'OK (1 test)' <<<"$ui"
for screen in home library playlist radio-stations radio lyrics history statistics; do
  "$adb" exec-out run-as app.meowwave.client cat "files/meowwave-ui-$screen.png" > "$ui_output/320-$screen.png"
  [[ -s "$ui_output/320-$screen.png" ]]
done

# A release-mode update of the actual debug-installed package must preserve a
# real signed-in private projection and start the normal non-debug WebView.
# This stage runs on the ephemeral CI emulator only, never on a user's phone.
"$adb" shell am force-stop app.meowwave.client
seed=$(timeout 120 "$adb" shell am instrument -w -e class app.meowwave.client.ReleaseUpgradeFixtureTest "$runner")
printf '%s\n' "$seed"
grep -Fq 'OK (1 test)' <<<"$seed"
"$adb" shell am force-stop app.meowwave.client
"$adb" shell wm size 390x844
"$adb" install -r "$release/emulator-upgrade.apk"
if "$adb" shell run-as app.meowwave.client id >/dev/null 2>&1; then
  echo "Release still permits run-as" >&2; exit 1
fi
"$adb" shell am start -W -n app.meowwave.client/.MainActivity
# The normal release WebView may restore a different tab after APK update.
# Navigate using the real accessibility tree, then require the exact persisted
# playlist. A signed-in shell or an empty Downloads page is not success.
navigation="$(dirname "${BASH_SOURCE[0]}")/android-release-library-nav.py"
python3 "$navigation" --self-test
ready=0
for _ in $(seq 1 30); do
  "$adb" shell rm -f /sdcard/meowwave-window.xml
  if "$adb" shell uiautomator dump /sdcard/meowwave-window.xml >/dev/null 2>&1; then
    xml=$("$adb" shell cat /sdcard/meowwave-window.xml)
    read -r action x y <<< "$(python3 "$navigation" <<< "$xml")"
    case "$action" in
      ready) ready=1; break ;;
      tap) "$adb" shell input tap "$x" "$y" ;;
      scroll) "$adb" shell input swipe 195 650 195 285 400 ;;
      wait) ;;
      *) echo "Unexpected release navigation action: $action" >&2; exit 1 ;;
    esac
  fi
  sleep 2
done
[[ "$ready" == 1 ]]
"$adb" exec-out screencap -p > "$ui_output/release-upgrade.png"
echo "Non-debug release upgrade retained the private signed-in library."
