#!/usr/bin/env bash
# Build a Linux AppImage and a .deb from the release freespeak binary.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN="${1:-$ROOT/target/release/freespeak}"
OUT="${2:-$ROOT/dist}"
VER="${FREESPEAK_VERSION:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)}"
ARCH="$(uname -m)"
case "$ARCH" in
  x86_64|amd64) DEB_ARCH=amd64 ; AI_ARCH=x86_64 ;;
  aarch64|arm64) DEB_ARCH=arm64 ; AI_ARCH=aarch64 ;;
  *) DEB_ARCH="$ARCH" ; AI_ARCH="$ARCH" ;;
esac

if [[ ! -x "$BIN" ]]; then
  echo "missing binary: $BIN" >&2
  exit 2
fi
mkdir -p "$OUT"
ICONS="$ROOT/branding/icon"
# Every size the app icon is drawn at, as hicolor app icons (pixel art: never resampled).
ICON_SIZES=(16 24 32 48 64 128 256 512)
DESKTOP="$ROOT/pack/linux/freespeak.desktop"
# The built-in themes' art, where the program looks beside /usr/bin (share/freespeak/assets),
# checked whole before anything is packed.
ship_theme_assets() {
  mkdir -p "$1/usr/share/freespeak/assets"
  cp -R "$ROOT/crates/freespeak-ui/assets/themes" "$1/usr/share/freespeak/assets/"
  find "$1/usr/share/freespeak" -type d -exec chmod 0755 {} +
  find "$1/usr/share/freespeak" -type f -exec chmod 0644 {} +
  python3 "$ROOT/pack/check-theme-assets.py" "$1/usr/share/freespeak/assets/themes"
}

# --- .deb ---
DEB_ROOT="$(mktemp -d)"
trap 'rm -rf "$DEB_ROOT"' EXIT
mkdir -p "$DEB_ROOT/DEBIAN" \
  "$DEB_ROOT/usr/bin" \
  "$DEB_ROOT/usr/share/applications" \
  "$DEB_ROOT/usr/share/doc/freespeak"
install -m 0755 "$BIN" "$DEB_ROOT/usr/bin/freespeak"
install -m 0644 "$DESKTOP" "$DEB_ROOT/usr/share/applications/freespeak.desktop"
for sz in "${ICON_SIZES[@]}"; do
  install -D -m 0644 "$ICONS/freespeak-icon-$sz.png" "$DEB_ROOT/usr/share/icons/hicolor/${sz}x${sz}/apps/freespeak.png"
done
install -m 0644 "$ROOT/LICENSE" "$DEB_ROOT/usr/share/doc/freespeak/copyright"
ship_theme_assets "$DEB_ROOT"
SIZE_KB="$(du -sk "$DEB_ROOT" | awk '{print $1}')"
cat > "$DEB_ROOT/DEBIAN/control" << CTRL
Package: freespeak
Version: $VER
Section: net
Priority: optional
Architecture: $DEB_ARCH
Maintainer: Ahmi Darrow <6326713+AhmiDarrow@users.noreply.github.com>
Installed-Size: $SIZE_KB
Depends: libasound2, curl
Homepage: https://github.com/AhmiDarrow/FreeSpeak
Description: Private chat and voice on a machine you control
 FreeSpeak is a local-first, end-to-end encrypted chat and voice app.
 The host is a ciphertext relay; it does not mix or transcode audio.
CTRL
# Make the package world-readable; mktemp dirs are 0700. Do this after
# control exists so chmod does not fail on a missing file.
find "$DEB_ROOT" -type d -exec chmod 0755 {} \;
chmod 0755 "$DEB_ROOT/usr/bin/freespeak"
find "$DEB_ROOT/usr/share/icons" -type f -exec chmod 0644 {} +
chmod 0644 "$DEB_ROOT/usr/share/applications/freespeak.desktop" \
  "$DEB_ROOT/usr/share/doc/freespeak/copyright" \
  "$DEB_ROOT/DEBIAN/control"
DEB="$OUT/freespeak_${VER}_${DEB_ARCH}.deb"
dpkg-deb --root-owner-group --build "$DEB_ROOT" "$DEB"
echo "wrote $DEB"

# --- AppDir / AppImage ---
APPDIR="$OUT/FreeSpeak.AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications"
install -m 0755 "$BIN" "$APPDIR/usr/bin/freespeak"
install -m 0644 "$DESKTOP" "$APPDIR/usr/share/applications/freespeak.desktop"
for sz in "${ICON_SIZES[@]}"; do
  install -D -m 0644 "$ICONS/freespeak-icon-$sz.png" "$APPDIR/usr/share/icons/hicolor/${sz}x${sz}/apps/freespeak.png"
done
install -m 0644 "$ICONS/freespeak-icon-256.png" "$APPDIR/freespeak.png"
ship_theme_assets "$APPDIR"
cp "$APPDIR/usr/share/applications/freespeak.desktop" "$APPDIR/freespeak.desktop"
# AppRun
cat > "$APPDIR/AppRun" << 'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export PATH="$HERE/usr/bin:${PATH:-}"
exec "$HERE/usr/bin/freespeak" "$@"
RUN
chmod 0755 "$APPDIR/AppRun"

AI="$OUT/FreeSpeak-${AI_ARCH}.AppImage"
# Tagged release assets and their SHA-256 digests from the upstream GitHub Releases API.
# The builder otherwise downloads a moving runtime to embed in the finished package.
TOOL_VERSION=1.9.1
RUNTIME_VERSION=20251108
case "$AI_ARCH" in
  x86_64)
    TOOL_HASH=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
    RUNTIME_HASH=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
    ;;
  aarch64)
    TOOL_HASH=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
    RUNTIME_HASH=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
    ;;
  i686)
    TOOL_HASH=7ad9ff47c203aae0149b18f6df9e3018b2e2f470ea644a0413e3ded39e9e3bdb
    RUNTIME_HASH=e72ea0b140a0a16e680713238a6f30aad278b62c4ca17919c554864124515498
    ;;
  armhf)
    TOOL_HASH=42b61cba5495d8aaf418a5c9a015a49b85ad92efabcbd3c341f1540440e4e23d
    RUNTIME_HASH=e9060d37577b8a29914ec12d8740add24e19ff29012fb1fa0f60daf62db0688d
    ;;
  *) TOOL_HASH= ;;
esac

check_sha256() {
  local actual
  actual="$(sha256sum < "$2")" || return
  [[ "${actual%% *}" == "${1,,}" ]]
}

TOOL=""
if [[ -n "$TOOL_HASH" ]]; then
  # Verify the same staged bytes that will run; a cache or explicit override
  # stays untouched, and a failed download is cleaned up by the existing trap.
  TOOL_STAGE="$(mktemp -d "$DEB_ROOT/appimage-tools.XXXXXXXX")"
  TOOL="$TOOL_STAGE/appimagetool"
  RUNTIME="$TOOL_STAGE/runtime"
  if [[ -n "${APPIMAGETOOL:-}" ]]; then
    cp -- "$APPIMAGETOOL" "$TOOL"
    TOOL_HASH="${APPIMAGETOOL_SHA256:-$TOOL_HASH}"
  elif [[ -f "$ROOT/pack/linux/appimagetool" ]]; then
    cp -- "$ROOT/pack/linux/appimagetool" "$TOOL"
  fi
  if [[ -z "${APPIMAGETOOL:-}" ]] && { [[ ! -f "$TOOL" ]] || ! check_sha256 "$TOOL_HASH" "$TOOL"; }; then
    curl -fsSL -o "$TOOL" "https://github.com/AppImage/appimagetool/releases/download/$TOOL_VERSION/appimagetool-$AI_ARCH.AppImage"
  fi
  if ! check_sha256 "$TOOL_HASH" "$TOOL"; then
    echo "appimagetool SHA-256 mismatch" >&2
    exit 1
  fi
  curl -fsSL -o "$RUNTIME" "https://github.com/AppImage/type2-runtime/releases/download/$RUNTIME_VERSION/runtime-$AI_ARCH"
  if ! check_sha256 "$RUNTIME_HASH" "$RUNTIME"; then
    echo "AppImage runtime SHA-256 mismatch" >&2
    exit 1
  fi
  chmod 0755 "$TOOL"
fi
if [[ -z "$TOOL" || ! -x "$TOOL" ]]; then
  echo "no pinned AppImage tools for $AI_ARCH; writing a portable AppDir tarball instead" >&2
  TAR="$OUT/FreeSpeak-${AI_ARCH}-AppDir.tar.gz"
  tar -C "$OUT" -czf "$TAR" FreeSpeak.AppDir
  echo "wrote $TAR"
else
  if ARCH="$AI_ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" --runtime-file "$RUNTIME" -n "$APPDIR" "$AI"; then
    chmod 0755 "$AI"
    echo "wrote $AI"
  else
    echo "appimagetool failed; writing a portable AppDir tarball instead" >&2
    TAR="$OUT/FreeSpeak-${AI_ARCH}-AppDir.tar.gz"
    tar -C "$OUT" -czf "$TAR" FreeSpeak.AppDir
    echo "wrote $TAR"
    exit 1
  fi
fi
