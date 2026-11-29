#!/usr/bin/env bash
# Install the .deb (and run the AppImage) and smoke the packaged client.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
DIST="${1:-$ROOT/dist}"
export FREESPEAK_AUDIO="${FREESPEAK_AUDIO:-null}"
export APPIMAGE_EXTRACT_AND_RUN="${APPIMAGE_EXTRACT_AND_RUN:-1}"

DEB="$(ls -1 "$DIST"/freespeak_*.deb 2>/dev/null | head -1 || true)"
if [[ -z "$DEB" ]]; then
  echo "no .deb in $DIST" >&2
  exit 2
fi
if sudo -n true 2>/dev/null; then
  echo "installing $DEB"
  sudo -n dpkg -i "$DEB" || { sudo -n apt-get update && sudo -n apt-get install -y -f && sudo -n dpkg -i "$DEB"; }
  BIN="$(command -v freespeak)"
  SHARE=/usr/share
else
  # A runner without passwordless sudo (one that is also someone's own
  # machine) gets the package unpacked, not installed: the same files, the
  # same program, nothing changed on the system, and no password prompt
  # for the job to hang on.
  echo "no passwordless sudo: checking $DEB unpacked instead of installed"
  UNPACKED="$(mktemp -d)"
  trap 'rm -rf "$UNPACKED"' EXIT
  dpkg-deb --info "$DEB" >/dev/null
  dpkg-deb -x "$DEB" "$UNPACKED"
  BIN="$UNPACKED/usr/bin/freespeak"
  SHARE="$UNPACKED/usr/share"
fi
test -x "$BIN"
"$BIN" --version
test -f "$SHARE/applications/freespeak.desktop"
python3 "$ROOT/pack/check-theme-assets.py" "$SHARE/freespeak/assets/themes"
echo "packaged --pair-smoke"
"$BIN" --pair-smoke

AI="$(ls -1 "$DIST"/FreeSpeak-*.AppImage 2>/dev/null | head -1 || true)"
if [[ -n "$AI" ]]; then
  chmod +x "$AI"
  echo "AppImage --version"
  "$AI" --version
  echo "AppImage --pair-smoke"
  "$AI" --pair-smoke
else
  echo "warning: no AppImage in $DIST; .deb smoke passed" >&2
fi
echo "linux install-check ok"
