#!/usr/bin/env bash
# Sign an APK with FreeSpeak's release key, replacing the debug signature a
# build gives it. Run by the release job on main only; nothing that builds
# branch code holds the key.
#
# The keystore comes in FREESPEAK_ANDROID_KEYSTORE_BASE64, its password in
# FREESPEAK_ANDROID_KEYSTORE_PASSWORD, the key's name in
# FREESPEAK_ANDROID_KEY_ALIAS (default "freespeak"). None of them is printed,
# and the passwords reach apksigner through its environment, not its
# command line.
#
# usage: sign-release.sh APK
set -euo pipefail
APK="${1:?usage: sign-release.sh APK}"
: "${FREESPEAK_ANDROID_KEYSTORE_BASE64:?the release keystore is not available}"
: "${FREESPEAK_ANDROID_KEYSTORE_PASSWORD:?the release keystore password is not available}"
ALIAS="${FREESPEAK_ANDROID_KEY_ALIAS:-freespeak}"

# The public release certificate in docs/android.md.
PIN=7000a9d39a39d3e5e3b1c6ad3293ba99f3fbc3a3fddea454e7aad1f80cba583e

SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/android-sdk}}"
TOOLS="$SDK/build-tools/35.0.0"
[[ -x "$TOOLS/apksigner" && -x "$TOOLS/zipalign" ]] || { echo "Android build-tools not found under $SDK" >&2; exit 2; }

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
chmod 700 "$WORK"
printf '%s' "$FREESPEAK_ANDROID_KEYSTORE_BASE64" | base64 -d > "$WORK/release.jks"
"$TOOLS/zipalign" -p -f 4 "$APK" "$WORK/aligned.apk"
export KS_PASS="$FREESPEAK_ANDROID_KEYSTORE_PASSWORD"
"$TOOLS/apksigner" sign \
  --ks "$WORK/release.jks" --ks-key-alias "$ALIAS" \
  --ks-pass env:KS_PASS --key-pass env:KS_PASS \
  --out "$WORK/signed.apk" "$WORK/aligned.apk"
# Refuse to hand on anything that is not signed by this key alone.
"$TOOLS/apksigner" verify --print-certs "$WORK/signed.apk" > "$WORK/certs.txt"
if grep -qi 'CN=Android Debug' "$WORK/certs.txt"; then
  echo "the APK is still signed with a debug key" >&2
  exit 1
fi
mapfile -t SIGNERS < <(sed -nE 's/^Signer #[0-9]+ certificate SHA-256 digest: ([0-9a-fA-F]+)$/\1/p' "$WORK/certs.txt")
if [[ "${#SIGNERS[@]}" != 1 || "${SIGNERS[0],,}" != "$PIN" ]]; then
  echo "The APK must have exactly one signer matching the pinned release certificate" >&2
  exit 1
fi
mv "$WORK/signed.apk" "$APK"
echo "signed $APK with the pinned release key"
