#!/usr/bin/env bash
# Emulator-side half of the four-platform room: wait for the host
# rendezvous, start the APK with --room-smoke, screencap, post done.
set -euo pipefail
. "$(dirname "$0")/ci-rendezvous.sh"

REPO="${GITHUB_REPOSITORY:?}"
SHA="${GITHUB_SHA:?}"
RUN_ID="${GITHUB_RUN_ID:?}"
EXPECT_PEERS="${EXPECT_PEERS:-3}"
TIMEOUT_SECS="${TIMEOUT_SECS:-1200}"
WAIT_SECS="${RENDEZVOUS_WAIT_SECS:-1200}"
COMMENT_PREFIX="FREESPEAK_RENDEZVOUS ${RUN_ID}"
DONE_PREFIX="FREESPEAK_ROOM_DONE ${RUN_ID}"
SCREENSHOT_DIR="${SCREENSHOT_DIR:-$PWD/dist/screenshots}"
PKG="app.freespeak.FreeSpeak"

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

mkdir -p "$SCREENSHOT_DIR"

APK=$(ls dist/new/FreeSpeak-*.apk | head -1)
# Fresh install: an AVD reused between runs keeps old app data (and an old
# host key, which TOFU would reject).
wait_for_system
adb uninstall "$PKG" >/dev/null 2>&1 || true
adb install -r "$APK"

echo "waiting for ${COMMENT_PREFIX}"
TOKEN=""
START_AT=""
deadline=$(( $(date +%s) + WAIT_SECS ))
while (( $(date +%s) < deadline )); do
  if [[ -n "${RENDEZVOUS_FILE:-}" ]]; then
    comments="$(cat "$RENDEZVOUS_FILE" 2>/dev/null || true)"
  else
    comments="$(gh api "repos/${REPO}/commits/${SHA}/comments" --paginate --jq "$RENDEZVOUS_JQ" || true)"
  fi
  while IFS= read -r line; do
    case "$line" in
      "${COMMENT_PREFIX} "*)
        parse_rendezvous "$line" || echo "ignoring a malformed rendezvous line" >&2
        ;;
    esac
  done <<< "$comments"
  if [[ -n "$TOKEN" ]]; then
    break
  fi
  sleep 5
done
if [[ -z "$TOKEN" ]]; then
  echo "did not receive a rendezvous comment in ${WAIT_SECS}s" >&2
  exit 1
fi

if [[ -n "$START_AT" ]]; then
  now=$(date +%s)
  if (( now < START_AT )); then
    echo "sleeping $(( START_AT - now ))s until shared start"
    sleep $(( START_AT - now ))
  fi
fi

# With a loopback advertise (host on the same machine), map the emulator's
# own 127.0.0.1:<port> to the host machine's port.
case "${ADVERTISE:-}" in
  127.0.0.1:*|localhost:*) adb reverse "tcp:${ADVERTISE##*:}" "tcp:${ADVERTISE##*:}" ;;
esac

# Clear any previous result, then start the activity (RemedyActivity) with extras.
adb logcat -c || true
# Write extras to a file and start via a quoted am command so a base64
# invite (which may contain +/=) is not eaten by the device shell.
inv=/data/local/tmp/freespeak-invite.txt
printf '%s' "$TOKEN" | adb shell "cat > $inv"
# shell-escape the token for the device-side am command
qtoken=$(printf "%s" "$TOKEN" | sed "s/'/'\\''/g")
am_start "am start -n ${PKG}/dev.remedyui.android.RemedyActivity --es freespeak_cmd room-smoke --es freespeak_invite '${qtoken}' --es freespeak_name Android --es freespeak_expect ${EXPECT_PEERS} --es freespeak_timeout ${TIMEOUT_SECS} --es freespeak_voice_secs ${FREESPEAK_SMOKE_VOICE_SECS:-30}"

ok=0
for i in $(seq 1 $(( TIMEOUT_SECS / 2 + 15 ))); do
  body="$(read_result)"
  if printf '%s\n' "$body" | grep -q "room-smoke ok"; then
    ok=1
    printf '%s\n' "$body"
    break
  fi
  if printf '%s\n' "$body" | grep -q "^error:"; then
    printf '%s\n' "$body"
    break
  fi
  sleep 2
done

# The picture is taken on the emulator only. A real phone's screen may be locked or asleep,
# and a capture there would show its owner's lock screen and notifications, not FreeSpeak.
if [[ "$(adb shell getprop ro.kernel.qemu 2>/dev/null | tr -d '\r')" == 1 ]]; then
  # The room-smoke run closes the app when it is done: open it again on the same data, as
  # the desktop clients do, so the picture is FreeSpeak and not the launcher.
  adb shell pm grant "$PKG" android.permission.RECORD_AUDIO 2>/dev/null || true
  am_start "am start -n ${PKG}/dev.remedyui.android.RemedyActivity" || true
  sleep 8
  # Git bash rewrites a bare /sdcard argument into
  # "C:/Program Files/Git/sdcard/..." before adb.exe. Exclude only that
  # prefix so the local screenshot path still converts.
  MSYS2_ARG_CONV_EXCL='/sdcard' adb shell screencap -p /sdcard/freespeak-room.png || true
  MSYS2_ARG_CONV_EXCL='/sdcard' adb pull /sdcard/freespeak-room.png "${SCREENSHOT_DIR}/android-room.png" || true
  MSYS2_ARG_CONV_EXCL='/sdcard' adb shell rm -f /sdcard/freespeak-room.png || true
else
  echo "a real device: no picture taken"
fi

status="ok"
if [[ "$ok" != 1 ]]; then
  status="failed"
fi
if [[ -n "${RENDEZVOUS_FILE:-}" ]]; then
  printf '%s\n' "${DONE_PREFIX} android ${status}" >> "${RENDEZVOUS_FILE}.done"
else
  gh api "repos/${REPO}/commits/${SHA}/comments" \
    -f body="${DONE_PREFIX} android ${status}" >/dev/null || true
fi

if [[ "$ok" != 1 ]]; then
  echo "android room-smoke failed" >&2
  read_result
  adb logcat -d -t 300 2>/dev/null | grep -iE "freespeak|rust|panic|AndroidRuntime" | tail -60 || true
  exit 1
fi
echo "android room-smoke ok"
