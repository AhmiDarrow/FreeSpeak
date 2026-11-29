#!/usr/bin/env bash
# Sign update-manifest.json with FREESPEAK_UPDATE_SK (hex) or a key file.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MANIFEST="${1:?usage: sign-update-manifest.sh MANIFEST.json [KEYFILE]}"
KEYFILE="${2:-}"
BIN="${FREESPEAK_BIN:-$ROOT/target/release/freespeak}"
if [[ -n "$KEYFILE" ]]; then
  exec "$BIN" --sign-update-manifest "$MANIFEST" --key "$KEYFILE"
fi
if [[ -z "${FREESPEAK_UPDATE_SK:-}" ]]; then
  echo "set FREESPEAK_UPDATE_SK or pass a key file" >&2
  exit 2
fi
# By name, not value: a value on the command line can be read by other processes.
export FREESPEAK_UPDATE_SK
exec "$BIN" --sign-update-manifest "$MANIFEST" --key-env FREESPEAK_UPDATE_SK
