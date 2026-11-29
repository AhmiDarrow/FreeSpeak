#!/usr/bin/env bash
# Wait for the host job's rendezvous comment, run --room-smoke, take a
# screenshot, and post a done comment.
set -euo pipefail
. "$(dirname "$0")/ci-rendezvous.sh"

BIN="${FREESPEAK_BIN:?set FREESPEAK_BIN}"
REPO="${GITHUB_REPOSITORY:?}"
SHA="${GITHUB_SHA:?}"
RUN_ID="${GITHUB_RUN_ID:?}"
PLATFORM="${FREESPEAK_PLATFORM:?set FREESPEAK_PLATFORM (linux|macos|windows|android)}"
NAME="${FREESPEAK_NAME:-$PLATFORM}"
EXPECT_PEERS="${EXPECT_PEERS:-3}"
TIMEOUT_SECS="${TIMEOUT_SECS:-1200}"
WAIT_SECS="${RENDEZVOUS_WAIT_SECS:-1200}"
DATA="${FREESPEAK_DATA_DIR:-$PWD/four-platform-${PLATFORM}}"
COMMENT_PREFIX="FREESPEAK_RENDEZVOUS ${RUN_ID}"
DONE_PREFIX="FREESPEAK_ROOM_DONE ${RUN_ID}"
SCREENSHOT_DIR="${SCREENSHOT_DIR:-$PWD/dist/screenshots}"

# Checkout deletes the host data dir, so each job mints a new host key.
# This client's dir can live outside the workspace (the WSL client uses
# /opt/freespeak-ci/room-linux) and would still trust the previous key.
# Joining then fails closed with a TOFU mismatch, and a leftover
# room-smoke.txt reprints the previous run as if this one had passed.
case "$DATA" in
  ""|/|/opt|/opt/freespeak-ci)
    echo "refusing to wipe data dir: ${DATA}" >&2
    exit 1
    ;;
esac
rm -rf "$DATA"
mkdir -p "$DATA" "$SCREENSHOT_DIR"
export FREESPEAK_AUDIO="${FREESPEAK_AUDIO:-null}"
# Overlap voice long enough for a software-emulated Android peer.
export FREESPEAK_SMOKE_VOICE_SECS="${FREESPEAK_SMOKE_VOICE_SECS:-30}"

echo "waiting for ${COMMENT_PREFIX}"
TOKEN=""
ADVERTISE=""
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
echo "rendezvous advertise=${ADVERTISE} start_at=${START_AT}"

if [[ -n "$START_AT" ]]; then
  now=$(date +%s)
  if (( now < START_AT )); then
    echo "sleeping $(( START_AT - now ))s until shared start"
    sleep $(( START_AT - now ))
  fi
fi

set +e
"$BIN" --room-smoke --invite "$TOKEN" --name "$NAME" --data "$DATA" \
  --expect-peers "$EXPECT_PEERS" --timeout-secs "$TIMEOUT_SECS" --tcp
smoke_rc=$?
set -e
if [[ -f "$DATA/room-smoke.txt" ]]; then
  cat "$DATA/room-smoke.txt"
fi
if [[ $smoke_rc -ne 0 ]]; then
  echo "room-smoke failed rc=$smoke_rc" >&2
  # Still try a screenshot and a done comment marked failed.
fi

# Launch the GUI against the same data dir long enough to screenshot.
screenshot="${SCREENSHOT_DIR}/${PLATFORM}-room.png"
case "$PLATFORM" in
  linux)
    if command -v Xvfb >/dev/null 2>&1; then
      Xvfb :99 -nolisten tcp -screen 0 1280x800x24 >/tmp/xvfb.log 2>&1 &
      echo $! > /tmp/xvfb.pid
      sleep 1
      # Under WSLg, WAYLAND_DISPLAY wins over DISPLAY and the window would open on the
      # Windows desktop, leaving the virtual screen blank.
      env -u WAYLAND_DISPLAY DISPLAY=:99 "$BIN" --data "$DATA" >/tmp/gui.log 2>&1 &
      echo $! > /tmp/gui.pid
      sleep 8
      if command -v import >/dev/null 2>&1; then
        DISPLAY=:99 import -window root "$screenshot" || true
      elif command -v scrot >/dev/null 2>&1; then
        DISPLAY=:99 scrot "$screenshot" || true
      elif command -v ffmpeg >/dev/null 2>&1; then
        ffmpeg -loglevel error -y -f x11grab -video_size 1280x800 -i :99 \
          -frames:v 1 "$screenshot" || true
      fi
      [[ -s "$screenshot" ]] && echo "screenshot: $screenshot" || echo "no screenshot tool worked" >&2
      kill "$(cat /tmp/gui.pid)" 2>/dev/null || true
      kill "$(cat /tmp/xvfb.pid)" 2>/dev/null || true
    fi
    ;;
  macos)
    "$BIN" --data "$DATA" >/tmp/gui.log 2>&1 &
    echo $! > /tmp/gui.pid
    sleep 8
    screencapture -x "$screenshot" || true
    kill "$(cat /tmp/gui.pid)" 2>/dev/null || true
    ;;
  windows)
    # Called from bash on the Windows runner (Git Bash).
    "$BIN" --data "$DATA" >/tmp/gui.log 2>&1 &
    echo $! > /tmp/gui.pid
    sleep 8
    # FreeSpeak's own window only, drawn by itself (PrintWindow): the runner is a real PC,
    # and CI keeps the window off-screen, so a screen grab would show the desktop instead.
    winpid="$(cat /proc/"$(cat /tmp/gui.pid)"/winpid 2>/dev/null || cat /tmp/gui.pid)"
    powershell.exe -NoProfile -Command "
      Add-Type -AssemblyName System.Drawing
      Add-Type -Namespace W -Name U -MemberDefinition '[DllImport(\"user32.dll\")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint f); [DllImport(\"user32.dll\")] public static extern bool GetWindowRect(IntPtr h, out RECT r); public struct RECT { public int L, T, R, B; }'
      \$h = [IntPtr]::Zero
      for (\$i = 0; \$i -lt 20 -and \$h -eq [IntPtr]::Zero; \$i++) { \$p = Get-Process -Id $winpid -ErrorAction SilentlyContinue; if (\$p) { \$h = \$p.MainWindowHandle }; if (\$h -eq [IntPtr]::Zero) { Start-Sleep -Milliseconds 500 } }
      if (\$h -eq [IntPtr]::Zero) { throw 'no FreeSpeak window' }
      \$r = New-Object W.U+RECT; [void][W.U]::GetWindowRect(\$h, [ref]\$r)
      \$bmp = New-Object System.Drawing.Bitmap ([Math]::Max(1, \$r.R - \$r.L)), ([Math]::Max(1, \$r.B - \$r.T))
      \$g = [System.Drawing.Graphics]::FromImage(\$bmp); \$dc = \$g.GetHdc()
      [void][W.U]::PrintWindow(\$h, \$dc, 2); \$g.ReleaseHdc(\$dc)
      \$bmp.Save('$(cygpath -w "$screenshot")')
    " || true
    kill "$(cat /tmp/gui.pid)" 2>/dev/null || true
    ;;
esac

status="ok"
if [[ $smoke_rc -ne 0 ]]; then
  status="failed"
fi
if [[ -n "${RENDEZVOUS_FILE:-}" ]]; then
  printf '%s\n' "${DONE_PREFIX} ${PLATFORM} ${status}" >> "${RENDEZVOUS_FILE}.done"
else
  gh api "repos/${REPO}/commits/${SHA}/comments" \
    -f body="${DONE_PREFIX} ${PLATFORM} ${status}" >/dev/null || true
fi

exit $smoke_rc
