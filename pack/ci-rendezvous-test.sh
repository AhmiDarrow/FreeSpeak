#!/usr/bin/env bash
# Self-test for ci-rendezvous.sh: run `bash pack/ci-rendezvous-test.sh`. Runs nothing else.
set -euo pipefail
. "$(dirname "$0")/ci-rendezvous.sh"

P="FREESPEAK_RENDEZVOUS 42"
fail=0
expect() { # expect ok|refused LINE
  ADVERTISE="" START_AT="" TOKEN=""
  if parse_rendezvous "$2"; then got=ok; else got=refused; fi
  if [[ "$got" != "$1" ]]; then echo "FAIL ($1 expected): $2" >&2; fail=1; fi
}
expect ok "$P advertise=bore.pub:1234 start_at=1790000000 token=freespeak-invite:AbC+/=_-"
expect ok "$P advertise=[::1]:7420 start_at=1790000000 token=freespeak-invite:AbC"
expect refused "$P advertise=bore.pub:1 start_at=a[\$(touch /tmp/x)] token=freespeak-invite:AbC"
expect refused "$P advertise=bore.pub:1 start_at=0123 token=freespeak-invite:AbC"
expect refused "$P advertise=x;rm:1 start_at=1 token=freespeak-invite:AbC"
expect refused "$P advertise=bore.pub:1 start_at=1 token=--apply-update"
expect refused "$P advertise=bore.pub:1 start_at=1 token=freespeak-invite:a'b"
expect refused "$P advertise=bore.pub:1 token=freespeak-invite:AbC"
valid_platform linux || { echo "FAIL: linux refused" >&2; fail=1; }
! valid_platform '*' || { echo "FAIL: * accepted" >&2; fail=1; }
[[ $fail == 0 ]] && echo "ci-rendezvous ok"
exit $fail
