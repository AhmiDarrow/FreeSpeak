#!/usr/bin/env bash
# Apply a signed update from OLD_PACKAGE to NEW_PACKAGE using a local
# releases JSON + update-manifest.json. Works for AppImage, raw binaries,
# a .deb update from an installed binary, and (on macOS) a .dmg installed
# into FREESPEAK_UPDATE_MACOS_DEST.
set -euo pipefail
OLD="${1:?usage: ci-e2e-update.sh OLD_PACKAGE NEW_PACKAGE MANIFEST SIG EXPECTED_VERSION}"
NEW="${2:?}"
MANIFEST="${3:?}"
SIG="${4:?}"
EXPECT="${5:?}"

WORKDIR="$(mktemp -d)"
cleanup() {
  if [[ -n "${HTTP_PID:-}" ]]; then
    kill "$HTTP_PID" 2>/dev/null || true
    wait "$HTTP_PID" 2>/dev/null || true
  fi
  rm -rf "$WORKDIR"
}
trap cleanup EXIT

# Keep a stable name for the running image.
EXT=""
case "$OLD" in
  *.AppImage) EXT=".AppImage" ;;
  *.dmg) EXT=".dmg" ;;
  *.apk) EXT=".apk" ;;
esac
OLD_RUN="$WORKDIR/FreeSpeak-current$EXT"
cp "$OLD" "$OLD_RUN"
chmod +x "$OLD_RUN" || true

# Serve the NEW package and the manifest under their real basenames.
SERVE="$WORKDIR/serve"
mkdir -p "$SERVE"
cp "$NEW" "$SERVE/$(basename "$NEW")"
cp "$MANIFEST" "$SERVE/update-manifest.json"
cp "$SIG" "$SERVE/update-manifest.json.sig"
# The parser still requires these Windows assets on every release object.
echo "placeholder" > "$SERVE/FreeSpeakSetup.exe"
python3 - "$SERVE" << 'PY' &
import hashlib
import http.server
import os
from pathlib import Path
import sys

os.chdir(sys.argv[1])
installer = Path("FreeSpeakSetup.exe")
digest = hashlib.sha256(installer.read_bytes()).hexdigest()
Path("SHA256SUMS.txt").write_text(f"{digest}  {installer.name}\n")

class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass

with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
    Path("port.tmp").write_text(str(server.server_port))
    Path("port.tmp").replace("port.txt")
    server.serve_forever()
PY
HTTP_PID=$!
for _ in $(seq 1 50); do
  if [[ -f "$SERVE/port.txt" ]]; then break; fi
  kill -0 "$HTTP_PID" 2>/dev/null || break
  sleep 0.1
done
if [[ ! -f "$SERVE/port.txt" ]]; then
  echo "update fixture server did not start" >&2
  exit 1
fi
PORT="$(cat "$SERVE/port.txt")"
BASE="http://127.0.0.1:${PORT}"

# releases.json — keep name close to browser_download_url (800 char window)
NEW_NAME="$(basename "$NEW")"
cat > "$SERVE/releases.json" << JSON
[
  {
    "tag_name": "v${EXPECT}",
    "assets": [
      {"name": "FreeSpeakSetup.exe", "browser_download_url": "${BASE}/FreeSpeakSetup.exe"},
      {"name": "SHA256SUMS.txt", "browser_download_url": "${BASE}/SHA256SUMS.txt"},
      {"name": "update-manifest.json", "browser_download_url": "${BASE}/update-manifest.json"},
      {"name": "update-manifest.json.sig", "browser_download_url": "${BASE}/update-manifest.json.sig"},
      {"name": "${NEW_NAME}", "browser_download_url": "${BASE}/${NEW_NAME}"}
    ]
  }
]
JSON

DATA="$WORKDIR/data"
mkdir -p "$DATA"
export FREESPEAK_DATA="$DATA"
export FREESPEAK_RELEASES_URL="${BASE}/releases.json"
export FREESPEAK_AUDIO="${FREESPEAK_AUDIO:-null}"
export APPIMAGE_EXTRACT_AND_RUN="${APPIMAGE_EXTRACT_AND_RUN:-1}"
unset FREESPEAK_UPDATE_SKIP_OPEN
export FREESPEAK_NO_UPDATE=0

# Apply. For AppImage / raw binary, APPIMAGE points at OLD_RUN so it is replaced.
UNAME="$(uname -s)"
if [[ "$UNAME" == Darwin ]]; then
  export FREESPEAK_UPDATE_KIND=dmg
  mkdir -p "$(dirname "${FREESPEAK_UPDATE_MACOS_DEST:-$HOME/Applications/FreeSpeak.app}")"
elif [[ "$NEW" == *.deb ]]; then
  export FREESPEAK_UPDATE_KIND=deb
else
  export APPIMAGE="$OLD_RUN"
  export FREESPEAK_UPDATE_KIND=appimage
fi

echo "applying update via $OLD_RUN"
"$OLD_RUN" --apply-update

# After AppImage replace, OLD_RUN should now be the new build.
# After dmg, FreeSpeak.app in ~/Applications (or FREESPEAK_UPDATE_MACOS_DEST).
# After deb, freespeak on PATH (usually /usr/bin/freespeak).
CHECK=""
if [[ "$UNAME" == Darwin ]]; then
  CHECK="${FREESPEAK_UPDATE_MACOS_DEST:-$HOME/Applications/FreeSpeak.app}/Contents/MacOS/freespeak"
elif [[ "$NEW" == *.deb ]]; then
  CHECK="$(command -v freespeak)"
else
  CHECK="$OLD_RUN"
  cmp "$NEW" "$CHECK"
fi
echo "checking $CHECK --version"
OUT="$("$CHECK" --version 2>&1)"
echo "$OUT"
echo "$OUT" | grep -Fx "FreeSpeak $EXPECT"
echo "e2e update ok: $EXPECT"
