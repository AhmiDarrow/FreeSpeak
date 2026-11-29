#!/usr/bin/env bash
# Start a FreeSpeak host on this runner and publish a rendezvous comment
# so Windows, Linux, macOS, and Android clients can join. Holds until the
# clients post done comments or TIMEOUT_SECS elapses.
set -euo pipefail
. "$(dirname "$0")/ci-rendezvous.sh"

BIN="${FREESPEAK_BIN:?set FREESPEAK_BIN}"
REPO="${GITHUB_REPOSITORY:?}"
SHA="${GITHUB_SHA:?}"
RUN_ID="${GITHUB_RUN_ID:?}"
TIMEOUT_SECS="${TIMEOUT_SECS:-1500}"
EXPECT_DONE="${EXPECT_DONE:-4}"
PORT="${FREESPEAK_HOST_PORT:-7420}"
DATA="${FREESPEAK_HOST_DATA:-$PWD/four-platform-host}"
COMMENT_PREFIX="FREESPEAK_RENDEZVOUS ${RUN_ID}"
DONE_PREFIX="FREESPEAK_ROOM_DONE ${RUN_ID}"

mkdir -p "$DATA" dist/screenshots
export FREESPEAK_AUDIO="${FREESPEAK_AUDIO:-null}"

# bore is kept in this user's own cache, not the shared /tmp, where another user could
# plant a binary for us to run.
BORE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/freespeak-ci/bore-v0.5.2"
BORE="$BORE_DIR/bore"
# sha256 of the release tarball. Empty: not checked. Set it from a download you have checked.
BORE_SHA256=""
install_bore() {
  local url="https://github.com/ekzhang/bore/releases/download/v0.5.2/bore-v0.5.2-x86_64-unknown-linux-musl.tar.gz"
  local tmp
  if [[ ! -x "$BORE" ]]; then
    mkdir -p "$BORE_DIR"
    chmod 700 "$BORE_DIR"
    tmp="$(mktemp -d "$BORE_DIR/dl.XXXXXX")"
    curl -fsSL "$url" -o "$tmp/bore.tgz"
    if [[ -n "$BORE_SHA256" ]]; then
      echo "$BORE_SHA256  $tmp/bore.tgz" | sha256sum -c - >&2
    fi
    tar -xzf "$tmp/bore.tgz" -C "$tmp"
    chmod +x "$tmp/bore"
    mv "$tmp/bore" "$BORE"
    rm -rf "$tmp"
  fi
}

start_tunnel() {
  install_bore
  mkdir -p /tmp/tunnels
  : > /tmp/tunnels/bore.log
  "$BORE" local "$PORT" --to bore.pub >/tmp/tunnels/bore.log 2>&1 &
  echo $! > /tmp/tunnels/bore.pid
  local i adv
  for i in $(seq 1 30); do
    if adv=$(grep -Eo 'bore\.pub:[0-9]+' /tmp/tunnels/bore.log | tail -1); then
      if [[ -n "$adv" ]]; then
        echo "$adv"
        return 0
      fi
    fi
    sleep 1
  done
  echo "bore tunnel did not come up:" >&2
  cat /tmp/tunnels/bore.log >&2 || true
  return 1
}

# TUNNEL=bore exposes the host on bore.pub for clients on other machines.
# TUNNEL=local advertises loopback: for clients on the same machine (the
# self-hosted box runners, plus the emulator through `adb reverse`). The box
# cannot use bore: its network intercepts raw outbound TCP.
TUNNEL="${TUNNEL:-bore}"
if [[ "$TUNNEL" == "local" ]]; then
  # ADVERTISE_HOST lets clients in WSL or an emulator on the same PC reach
  # the host through a host-side adapter address instead of loopback.
  ADVERTISE="${ADVERTISE_HOST:-127.0.0.1}:${PORT}"
  : > /tmp/tunnels/bore.pid 2>/dev/null || { mkdir -p /tmp/tunnels; : > /tmp/tunnels/bore.pid; }
else
  ADVERTISE="$(start_tunnel)"
fi
echo "tunnel=$TUNNEL advertise=$ADVERTISE"

# The host reads chat from stdin and quits on EOF, so feed it a pipe that
# stays open; $! is the host (last in the pipeline).
sleep 100000 | "$BIN" host --bind "0.0.0.0:${PORT}" --advertise "$ADVERTISE" \
  --data "$DATA" --invite-out "$DATA/invite.txt" \
  >/tmp/tunnels/host.log 2>&1 &
echo $! > /tmp/tunnels/host.pid

TOKEN=""
for i in $(seq 1 30); do
  if [[ -s "$DATA/invite.txt" ]]; then
    TOKEN="$(tr -d '[:space:]' < "$DATA/invite.txt")"
    break
  fi
  sleep 1
done
if [[ -z "$TOKEN" ]]; then
  echo "host did not write an invite" >&2
  cat /tmp/tunnels/host.log >&2 || true
  exit 1
fi

# Give clients a shared start instant so a slow emulator can still overlap.
START_AT=$(( $(date +%s) + 45 ))
BODY="${COMMENT_PREFIX} advertise=${ADVERTISE} start_at=${START_AT} token=${TOKEN}"
# RENDEZVOUS_FILE: every client is on this machine (or sees this file via
# WSL's /mnt/c), so rendezvous and done markers use files, not comments.
if [[ -n "${RENDEZVOUS_FILE:-}" ]]; then
  printf '%s\n' "$BODY" > "${RENDEZVOUS_FILE}.tmp" && mv "${RENDEZVOUS_FILE}.tmp" "$RENDEZVOUS_FILE"
else
  gh api "repos/${REPO}/commits/${SHA}/comments" -f body="$BODY" >/tmp/tunnels/comment.json
fi
echo "published rendezvous: ${COMMENT_PREFIX} advertise=${ADVERTISE} start_at=${START_AT}"

deadline=$(( $(date +%s) + TIMEOUT_SECS ))
# Space-separated platform names. Git bash parses ${!array[*]:-default} as
# indirect expansion of the values, so three stored "1"s abort the host with
# "1 1 1: invalid variable name" after the clients have already finished.
# macOS bash 3 also has no associative arrays. Names are single tokens.
seen_list=""
note_done() {
  local plat="$1" p
  [[ -n "$plat" ]] || return 0
  for p in $seen_list; do
    [[ "$p" == "$plat" ]] && return 0
  done
  seen_list="${seen_list:+$seen_list }$plat"
}
seen_count() {
  local n=0 p
  for p in $seen_list; do
    n=$((n + 1))
  done
  echo "$n"
}
while (( $(date +%s) < deadline )); do
  if ! kill -0 "$(cat /tmp/tunnels/host.pid)" 2>/dev/null; then
    echo "host process exited early" >&2
    cat /tmp/tunnels/host.log >&2 || true
    exit 1
  fi
  if [[ -n "${RENDEZVOUS_FILE:-}" ]]; then
    comments="$(cat "${RENDEZVOUS_FILE}.done" 2>/dev/null || true)"
  else
    comments="$(gh api "repos/${REPO}/commits/${SHA}/comments" --paginate --jq "$RENDEZVOUS_JQ" || true)"
  fi
  while IFS= read -r line; do
    case "$line" in
      ${DONE_PREFIX}*)
        plat="${line#${DONE_PREFIX} }"
        plat="${plat%% *}"
        valid_platform "$plat" && note_done "$plat"
        ;;
    esac
  done <<< "$comments"
  seen_n="$(seen_count)"
  echo "done platforms: ${seen_list:-none} (${seen_n}/${EXPECT_DONE})"
  if (( seen_n >= EXPECT_DONE )); then
    echo "all clients finished"
    # Stay up a little longer so late screenshots/GUI still have a host.
    sleep 20
    kill "$(cat /tmp/tunnels/host.pid)" 2>/dev/null || true
    kill $(cat /tmp/tunnels/bore.pid) 2>/dev/null || true
    exit 0
  fi
  sleep 10
done

echo "timed out waiting for ${EXPECT_DONE} client done comments" >&2
echo "saw: ${seen_list:-none}" >&2
cat /tmp/tunnels/host.log >&2 || true
kill "$(cat /tmp/tunnels/host.pid)" 2>/dev/null || true
kill $(cat /tmp/tunnels/bore.pid) 2>/dev/null || true
exit 1
