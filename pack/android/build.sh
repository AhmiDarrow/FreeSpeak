#!/usr/bin/env bash
# Cross-compile libfreespeak.so with cargo-ndk and wrap it in an APK: Gradle builds
# FreeSpeak's own Java (the update installer) and resources, then the RemedyUI Android
# bridge's dex is added and the APK signed with the debug key. See docs/android.md.
# Needs python3 and the Android build-tools (zipalign, apksigner) besides Gradle.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
OUT="${1:-$ROOT/dist}"
ABIS="${FREESPEAK_ANDROID_ABIS:-arm64-v8a,x86_64}"
VER="${FREESPEAK_VERSION:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)}"
export FREESPEAK_VERSION="$VER"
JNI="$ROOT/pack/android/app/src/main/jniLibs"
rm -rf "$JNI"
mkdir -p "$JNI" "$OUT"

if ! command -v cargo-ndk >/dev/null 2>&1; then
  echo "cargo-ndk is required (cargo install cargo-ndk)" >&2
  exit 2
fi
if [[ -z "${ANDROID_NDK_HOME:-}${ANDROID_NDK_ROOT:-}" ]]; then
  if [[ -d "${ANDROID_HOME:-}/ndk" ]]; then
    export ANDROID_NDK_HOME="$(ls -d "${ANDROID_HOME}/ndk"/* | tail -1)"
  fi
fi

IFS=',' read -ra ABI_ARR <<< "$ABIS"
# minSdk 26 (AAudio needs API 26+); keep in sync with app/build.gradle.
NDK_ARGS=(--platform "${FREESPEAK_ANDROID_API:-26}")
for abi in "${ABI_ARR[@]}"; do
  NDK_ARGS+=(-t "$abi")
done

echo "building libfreespeak.so for $ABIS"
pushd "$ROOT" >/dev/null
# FREESPEAK_CARGO_FEATURES=ci-hooks makes the test variant CI drives with
# intent extras. Leave it unset for the package people install.
FEATURE_ARGS=()
if [[ -n "${FREESPEAK_CARGO_FEATURES:-}" ]]; then
  FEATURE_ARGS=(--features "$FREESPEAK_CARGO_FEATURES")
  echo "cargo features: $FREESPEAK_CARGO_FEATURES"
fi
# Nothing on a phone reads the symbols.
env FREESPEAK_AUDIO="${FREESPEAK_AUDIO:-}" CARGO_PROFILE_RELEASE_STRIP=symbols cargo ndk "${NDK_ARGS[@]}" \
  -o "$JNI" \
  build --locked --release -p freespeak-cli "${FEATURE_ARGS[@]}"
popd >/dev/null

# cargo-ndk writes lib/<abi>/libfreespeak.so — copy if needed
if [[ ! -d "$JNI/arm64-v8a" && ! -d "$JNI/x86_64" ]]; then
  echo "cargo-ndk did not write jniLibs under $JNI" >&2
  find "$JNI" -type f | head
  exit 2
fi

GRADLE="${GRADLE:-}"
if [[ -z "$GRADLE" ]]; then
  if [[ -x "$ROOT/pack/android/gradlew" ]]; then
    GRADLE="$ROOT/pack/android/gradlew"
  elif command -v gradle >/dev/null 2>&1; then
    GRADLE=gradle
  else
    # setup-gradle@v4 logs "Provisioned Gradle executable" under RUNNER_TEMP
    # and still leaves `gradle` off PATH on the box runners.
    shopt -s nullglob
    candidates=()
    if [[ -n "${RUNNER_TEMP:-}" ]]; then
      candidates=("${RUNNER_TEMP}"/.gradle-actions/gradle-installations/installs/gradle-*/bin/gradle)
    fi
    shopt -u nullglob
    if [[ ${#candidates[@]} -gt 0 && -x "${candidates[${#candidates[@]}-1]}" ]]; then
      GRADLE="${candidates[${#candidates[@]}-1]}"
    else
      echo "gradle not found" >&2
      exit 2
    fi
  fi
fi
echo "using gradle: $GRADLE"

pushd "$ROOT/pack/android" >/dev/null
"$GRADLE" assembleRelease --no-daemon
popd >/dev/null

APK="$(find "$ROOT/pack/android/app/build/outputs/apk" -name "*.apk" | head -1)"
if [[ -z "$APK" ]]; then
  echo "gradle produced no apk" >&2
  exit 2
fi

# RemedyUI's Android bridge: the activity, notifications and the foreground service the
# manifest names are its Java, shipped compiled in the bridge crate (dex/classes.dex). It
# goes in as the APK's next classesN.dex beside FreeSpeak's own classes, then the APK is
# aligned and signed again with the debug key Gradle signed it with.
BRIDGE_DEX="${FREESPEAK_BRIDGE_DEX:-}"
if [[ -z "$BRIDGE_DEX" ]]; then
  BRIDGE_DEX="$(cd "$ROOT" && cargo metadata --format-version 1 --locked --filter-platform aarch64-linux-android \
    | python3 -I "$ROOT/pack/android/bridge-dex.py" locate)"
fi
SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/android-sdk}}"
TOOLS="$(ls -d "$SDK"/build-tools/* 2>/dev/null | sort -V | tail -1)"
tool() {
  for t in "$TOOLS/$1" "$TOOLS/$1.exe" "$TOOLS/$1.bat"; do
    if [[ -f "$t" ]]; then echo "$t"; return; fi
  done
  echo "Android build-tools ($1) not found under $SDK" >&2
  exit 2
}
ZIPALIGN="$(tool zipalign)"
APKSIGNER="$(tool apksigner)"
KEYSTORE="${ANDROID_USER_HOME:-$HOME/.android}/debug.keystore"
if [[ ! -f "$KEYSTORE" ]]; then
  echo "Gradle's debug keystore is missing: $KEYSTORE" >&2
  exit 2
fi
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
python3 -I "$ROOT/pack/android/bridge-dex.py" add "$APK" "$BRIDGE_DEX" "$WORK/unsigned.apk"
"$ZIPALIGN" -p -f 4 "$WORK/unsigned.apk" "$WORK/aligned.apk"
DEST="$OUT/FreeSpeak-${VER}.apk"
if [[ ${FREESPEAK_CARGO_FEATURES:-} =~ (^|[[:space:],])([^[:space:],]+/)?ci-hooks($|[[:space:],]) ]]; then
  DEST="$OUT/FreeSpeak-ci-${VER}.apk"
fi
"$APKSIGNER" sign --ks "$KEYSTORE" --ks-key-alias androiddebugkey \
  --ks-pass pass:android --key-pass pass:android --v4-signing-enabled false \
  --out "$DEST" "$WORK/aligned.apk"
python3 -I "$ROOT/pack/check-theme-assets.py" "$DEST" assets/themes
echo "wrote $DEST"
