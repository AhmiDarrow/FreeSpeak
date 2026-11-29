#!/usr/bin/env bash
# Install or reuse an Android SDK + NDK on a self-hosted Linux runner.
# ubuntu-latest already has cmdline-tools under /usr/local/lib/android/sdk;
# this box does not, so we fall back to $HOME/android-sdk.
set -euo pipefail

SIGNER_ONLY="${FREESPEAK_ANDROID_SIGNER_ONLY:-0}"
if [[ "$SIGNER_ONLY" == 1 ]]; then
  # Signing gets an empty SDK so tools left by a build job are never reused.
  ANDROID_HOME=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/freespeak-signing-sdk.XXXXXXXX")
elif [[ -z "${ANDROID_HOME:-}" || ! -d "${ANDROID_HOME}" ]]; then
  if [[ -d /usr/local/lib/android/sdk ]]; then
    ANDROID_HOME=/usr/local/lib/android/sdk
  else
    ANDROID_HOME="${ANDROID_SDK_ROOT:-$HOME/android-sdk}"
  fi
fi
mkdir -p "$ANDROID_HOME"
export ANDROID_HOME
# Several jobs on the same self-hosted box can reach this at once.
exec 9>"$ANDROID_HOME/.freespeak-sdk.lock"
flock 9
export ANDROID_SDK_ROOT="$ANDROID_HOME"

find_sdkmanager() {
  local d
  for d in \
    "$ANDROID_HOME/cmdline-tools/latest/bin" \
    "$ANDROID_HOME/cmdline-tools/16.0/bin" \
    "$ANDROID_HOME/cmdline-tools/bin"; do
    if [[ -x "$d/sdkmanager" ]]; then
      echo "$d"
      return 0
    fi
  done
  return 1
}

BIN=""
if BIN=$(find_sdkmanager); then
  echo "using existing sdkmanager in $BIN"
else
  echo "installing Android cmdline-tools into $ANDROID_HOME"
  tmp=$(mktemp -d)
  trap 'rm -rf -- "$tmp"' EXIT
  # SHA-256 of the versioned Linux archive downloaded from Google's Android SDK repository.
  curl -fsSL -o "$tmp/cmdtools.zip" \
    "https://dl.google.com/android/repository/commandlinetools-linux-11076708_latest.zip"
  printf '%s  %s\n' '2d2d50857e4eb553af5a6dc3ad507a17adf43d115264b1afc116f95c92e5e258' "$tmp/cmdtools.zip" | sha256sum --check --status
  unzip -q "$tmp/cmdtools.zip" -d "$tmp"
  mkdir -p "$ANDROID_HOME/cmdline-tools/latest"
  # The zip's top folder is "cmdline-tools"; move its contents into latest/.
  mv "$tmp/cmdline-tools"/* "$ANDROID_HOME/cmdline-tools/latest/"
  rm -rf -- "$tmp"
  trap - EXIT
  BIN="$ANDROID_HOME/cmdline-tools/latest/bin"
fi

export PATH="$BIN:$ANDROID_HOME/platform-tools:$PATH"
command -v sdkmanager
yes | sdkmanager --licenses >/dev/null || true
if [[ "$SIGNER_ONLY" == 1 ]]; then
  sdkmanager --install "build-tools;35.0.0"
else
  sdkmanager --install \
    "ndk;27.2.12479018" \
    "platform-tools" \
    "platforms;android-35" \
    "build-tools;35.0.0" \
    "emulator" \
    "system-images;android-30;google_apis;x86_64"
fi

echo "ANDROID_HOME=$ANDROID_HOME" >> "${GITHUB_ENV:-/dev/null}"
echo "ANDROID_SDK_ROOT=$ANDROID_HOME" >> "${GITHUB_ENV:-/dev/null}"
if [[ "$SIGNER_ONLY" != 1 ]]; then
  echo "ANDROID_NDK_HOME=$ANDROID_HOME/ndk/27.2.12479018" >> "${GITHUB_ENV:-/dev/null}"
  if [[ -n "${GITHUB_PATH:-}" ]]; then
    echo "$BIN" >> "$GITHUB_PATH"
    echo "$ANDROID_HOME/platform-tools" >> "$GITHUB_PATH"
    echo "$ANDROID_HOME/ndk/27.2.12479018" >> "$GITHUB_PATH"
    echo "$ANDROID_HOME/emulator" >> "$GITHUB_PATH"
  fi
  echo "ANDROID_NDK_HOME=$ANDROID_HOME/ndk/27.2.12479018"
fi
echo "ANDROID_HOME=$ANDROID_HOME"
