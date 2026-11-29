#!/usr/bin/env bash
# Build a (preferably universal) ad-hoc-signed FreeSpeak.app and a .dmg.
# Notarization is not performed; see docs/macos-signing.md.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
OUT="${1:-$ROOT/dist}"
VER="${FREESPEAK_VERSION:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)}"
mkdir -p "$OUT"

build_one() {
  local triple="$1"
  local dest="$2"
  # FREESPEAK_CARGO_FEATURES=ci-hooks makes the test build CI drives; a
  # package people use is built without it.
  env FREESPEAK_AUDIO="${FREESPEAK_AUDIO:-}" cargo build --locked --offline --release -p freespeak-cli --target "$triple" \
    ${FREESPEAK_CARGO_FEATURES:+--features "$FREESPEAK_CARGO_FEATURES"}
  mkdir -p "$(dirname "$dest")"
  cp "$ROOT/target/${triple}/release/freespeak" "$dest"
}

HOST="$(uname -m)"
case "$HOST" in
  arm64|aarch64) HOST_TRIPLE=aarch64-apple-darwin ;;
  x86_64) HOST_TRIPLE=x86_64-apple-darwin ;;
  *) echo "unsupported macOS arch $HOST" >&2; exit 2 ;;
esac

# Try a universal image: host + the other arch. If the cross target is
# missing, fall back to a host-only app and still label the dmg "universal"
# only when both slices are present.
OTHER=""
if [[ "$HOST_TRIPLE" == "aarch64-apple-darwin" ]]; then
  OTHER=x86_64-apple-darwin
else
  OTHER=aarch64-apple-darwin
fi

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
build_one "$HOST_TRIPLE" "$STAGE/freespeak.$HOST_TRIPLE"
ARCH_LABEL="host"
if rustup target list --installed | grep -qx "$OTHER"; then
  if build_one "$OTHER" "$STAGE/freespeak.$OTHER"; then
    lipo -create -output "$STAGE/freespeak" \
      "$STAGE/freespeak.$HOST_TRIPLE" "$STAGE/freespeak.$OTHER"
    ARCH_LABEL="universal"
  else
    echo "cross-compile for $OTHER failed; shipping host-only" >&2
    cp "$STAGE/freespeak.$HOST_TRIPLE" "$STAGE/freespeak"
    ARCH_LABEL="$HOST"
  fi
else
  echo "target $OTHER not installed; shipping host-only" >&2
  cp "$STAGE/freespeak.$HOST_TRIPLE" "$STAGE/freespeak"
  ARCH_LABEL="$HOST"
fi

APP="$STAGE/FreeSpeak.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$STAGE/freespeak" "$APP/Contents/MacOS/freespeak"
chmod 0755 "$APP/Contents/MacOS/freespeak"
sed "s/@@VERSION@@/$VER/g" "$ROOT/pack/macos/Info.plist.in" > "$APP/Contents/Info.plist"
# The built-in themes' art, where the program looks from Contents/MacOS (../Resources/assets),
# checked whole before the app is signed.
mkdir -p "$APP/Contents/Resources/assets"
cp -R "$ROOT/crates/freespeak-ui/assets/themes" "$APP/Contents/Resources/assets/"
python3 "$ROOT/pack/check-theme-assets.py" "$APP/Contents/Resources/assets/themes"

# Icon: the iconset from the sizes the app icon is drawn at (pixel art: never resampled).
ICONS="$ROOT/branding/icon"
if command -v iconutil >/dev/null; then
  ICONSET="$STAGE/freespeak.iconset"
  mkdir -p "$ICONSET"
  for sz in 16 32 128 256 512; do
    cp "$ICONS/freespeak-icon-$sz.png" "$ICONSET/icon_${sz}x${sz}.png"
    cp "$ICONS/freespeak-icon-$((sz * 2)).png" "$ICONSET/icon_${sz}x${sz}@2x.png"
  done
  iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/freespeak.icns"
else
  cp "$ICONS/freespeak-icon-512.png" "$APP/Contents/Resources/freespeak.png"
fi

# Ad-hoc sign only. A paid Developer ID is required for notarization;
# we do not buy or enroll anything here.
if command -v codesign >/dev/null; then
  codesign --force --deep --sign - \
    --entitlements "$ROOT/pack/macos/FreeSpeak.entitlements" \
    "$APP"
  codesign -dv --verbose=2 "$APP" || true
fi

# DMG
DMGROOT="$STAGE/dmg"
mkdir -p "$DMGROOT"
cp -R "$APP" "$DMGROOT/FreeSpeak.app"
ln -s /Applications "$DMGROOT/Applications"
DMG="$OUT/FreeSpeak-${ARCH_LABEL}.dmg"
rm -f "$DMG"
hdiutil create -volname FreeSpeak -srcfolder "$DMGROOT" -ov -format UDZO "$DMG"
# Also keep a copy of the .app next to the dmg for CI smoke without attach.
rm -rf "$OUT/FreeSpeak.app"
cp -R "$APP" "$OUT/FreeSpeak.app"
echo "wrote $DMG ($ARCH_LABEL)"
echo "ARCH_LABEL=$ARCH_LABEL"
