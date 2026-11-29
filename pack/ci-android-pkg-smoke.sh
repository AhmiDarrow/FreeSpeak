#!/usr/bin/env bash
# Emulator smoke for the Android package: install the built APK, run the
# in-app pair smoke and wait for its result. Kept in a file because
# android-emulator-runner runs each line of an inline script in its own shell.
set -euo pipefail

# Release APKs are not debuggable, so `run-as` cannot read the app's files.
# The app also logs each command result to logcat under FreeSpeakCmd.
read_result() {
  adb logcat -d -s FreeSpeakCmd:I -v raw 2>/dev/null | grep -v '^--------- ' | tail -1 || true
}

# Under software emulation system_server can still be settling (or restart)
# after boot; wait until the activity manager answers before `am start`.
wait_for_system() {
  for _ in $(seq 1 150); do
    if [[ "$(adb shell service check activity 2>/dev/null)" == *': found'* ]] \
        && [[ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" == 1 ]]; then
      return 0
    fi
    sleep 2
  done
  echo "activity manager did not come up" >&2
  return 1
}

# Retry `am start` a few times; a busy emulator can drop the first one.
am_start() {
  for _ in 1 2 3 4 5; do
    wait_for_system || true
    adb shell "$1" >/tmp/am-start.txt 2>&1 || true
    if grep -q '^Error\|Can.t find service' /tmp/am-start.txt; then
      cat /tmp/am-start.txt >&2
      sleep 5
      continue
    fi
    cat /tmp/am-start.txt
    return 0
  done
  return 1
}
APK=$(ls dist/new/FreeSpeak-*.apk | head -1)
test -n "$APK"
# Fresh install: an AVD reused between runs keeps old app data.
wait_for_system
adb uninstall app.freespeak.FreeSpeak >/dev/null 2>&1 || true
adb install -r "$APK"
adb shell pm list packages | grep freespeak
adb logcat -c || true
am_start "am start -n app.freespeak.FreeSpeak/dev.remedyui.android.RemedyActivity --es freespeak_cmd --pair-smoke --es freespeak_voice_secs ${FREESPEAK_SMOKE_VOICE_SECS:-90}"
ok=0
for _ in $(seq 1 150); do
  read_result > /tmp/android-smoke.txt
  if grep -q "pair-smoke ok" /tmp/android-smoke.txt; then
    ok=1
    break
  fi
  if grep -q "^error:" /tmp/android-smoke.txt; then
    break
  fi
  sleep 2
done
cat /tmp/android-smoke.txt || true
test "$ok" = 1
echo "android emulator pair-smoke ok"
