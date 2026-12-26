#!/usr/bin/env bash
# Configure only the freshly created, disposable API 29 CI emulator.
set -euo pipefail
adb="${1:?ADB executable is required}"
property() { timeout 10 "$adb" shell getprop "$1" | tr -d '\r'; }
system_pid() { timeout 10 "$adb" shell pidof system_server | tr -d '\r'; }
wait_for_shell_uid() {
  local expected="$1"
  local deadline=$((SECONDS + 60))
  while (( SECONDS < deadline )); do
    if [[ "$(timeout 10 "$adb" shell id -u 2>/dev/null | tr -d '\r' || true)" == "$expected" ]]; then
      return 0
    fi
    sleep 2
  done
  echo "ADB did not switch to UID $expected" >&2
  return 1
}

[[ "${ANDROID_SERIAL:-}" == emulator-5554 && "$(property ro.kernel.qemu)" == 1 && "$(property ro.build.version.sdk)" == 29 ]]
[[ "$(timeout 10 "$adb" emu avd name | tr -d '\r' | sed -n '1p')" == meowwave-ci-api29 ]]
old_pid=$(system_pid)
[[ "$old_pid" =~ ^[0-9]+$ ]]
echo "API 29 ART heap before restart: size=$(property dalvik.vm.heapsize), growth=$(property dalvik.vm.heapgrowthlimit), system_server=$old_pid"

# API 29's ranchu init sets dalvik.vm.heapsize on boot, after zygote-start.
# AndroidRuntime can consequently start the VM with its 16 MiB fallback even
# when getprop later reports a large heap. Restart the framework once with a
# normal phone heap profile before MeowWave is installed. This is not a retry
# of an app test, an app largeHeap flag, or a change to the release package.
timeout 30 "$adb" root
wait_for_shell_uid 0
timeout 30 "$adb" shell stop
# stop/start are asynchronous init commands. Let both zygotes and the old
# system_server die before starting the replacement framework.
deadline=$((SECONDS + 60))
stopped=0
while (( SECONDS < deadline )); do
  secondary=$(property init.svc.zygote_secondary 2>/dev/null || true)
  if [[ "$(property init.svc.zygote 2>/dev/null || true)" == stopped &&
    ( -z "$secondary" || "$secondary" == stopped ) &&
    -z "$(system_pid 2>/dev/null || true)" ]]; then
    stopped=1
    break
  fi
  sleep 2
done
[[ "$stopped" == 1 ]] || { echo "API 29 framework did not stop" >&2; exit 1; }
# The previous boot's property can survive a framework-only restart.
timeout 30 "$adb" shell setprop sys.boot_completed 0
[[ "$(property sys.boot_completed)" == 0 ]]
timeout 30 "$adb" shell setprop dalvik.vm.heapsize 512m
timeout 30 "$adb" shell setprop dalvik.vm.heapgrowthlimit 256m
[[ "$(property dalvik.vm.heapsize)" == 512m && "$(property dalvik.vm.heapgrowthlimit)" == 256m ]]
timeout 30 "$adb" shell start
timeout 30 "$adb" unroot
wait_for_shell_uid 2000

# A successful property write alone proves nothing about an already-running
# ART VM. Require a new system_server and working package service before the
# same unchanged non-root launch, instrumentation and release-upgrade tests.
deadline=$((SECONDS + 180))
ready_pid=""
while (( SECONDS < deadline )); do
  new_pid=$(system_pid 2>/dev/null || true)
  if [[ "$new_pid" =~ ^[0-9]+$ && "$new_pid" != "$old_pid" && "$(property sys.boot_completed 2>/dev/null || true)" == 1 ]] &&
    [[ "$(timeout 10 "$adb" shell cmd package path android 2>/dev/null | tr -d '\r' || true)" == package:* ]] &&
    [[ "$(timeout 10 "$adb" shell am get-current-user 2>/dev/null | tr -d '\r' || true)" == 0 ]]; then
    # Require two consecutive observations of the same freshly booted server.
    # A registered package binder alone is not proof its internals are ready.
    if [[ "$ready_pid" == "$new_pid" ]]; then
      [[ "$(property dalvik.vm.heapsize)" == 512m && "$(property dalvik.vm.heapgrowthlimit)" == 256m ]]
      echo "API 29 ART heap ready: size=512m, growth=256m, system_server=$new_pid; non-root ADB"
      exit 0
    fi
    ready_pid="$new_pid"
  else
    ready_pid=""
  fi
  sleep 3
done
echo 'API 29 framework did not restart with the configured ART heap' >&2
exit 1
