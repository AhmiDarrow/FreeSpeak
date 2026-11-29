#!/usr/bin/env bash
# Sign an update manifest for the update test with a key made for this run.
#
# The real update key never enters a build job: build jobs run the branch's
# own code on our machines, for pushes and pull requests alike. The test's
# old app is a test build (the ci-hooks feature), which trusts the key named
# in FREESPEAK_UPDATE_PUB_HEX; this script writes that and the switch that
# allows it to $GITHUB_ENV for the steps after. A build people use never
# reads either.
#
# usage: ci-sign-test-manifest.sh FREESPEAK_BIN MANIFEST.json
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${1:?usage: ci-sign-test-manifest.sh FREESPEAK_BIN MANIFEST.json}"
MANIFEST="${2:?}"
KEYDIR="$(mktemp -d)"
trap 'rm -rf "$KEYDIR"' EXIT
"$BIN" --gen-update-keypair "$KEYDIR" >/dev/null
FREESPEAK_BIN="$BIN" "$ROOT/pack/sign-update-manifest.sh" "$MANIFEST" "$KEYDIR/update-key.sk" >/dev/null
test -s "$(dirname "$MANIFEST")/update-manifest.json.sig"
PUB="$(tr -d '[:space:]' < "$KEYDIR/update-key.pub")"
if [[ -n "${GITHUB_ENV:-}" ]]; then
  {
    echo "FREESPEAK_UPDATE_ALLOW_PUB_OVERRIDE=1"
    echo "FREESPEAK_UPDATE_PUB_HEX=$PUB"
  } >> "$GITHUB_ENV"
fi
echo "signed $MANIFEST with a key made for this run (public $PUB)"
