#!/usr/bin/env bash
# Decide whether the Android emulator may use KVM on this self-hosted box.
#
# On the box, /dev/kvm exists and `emulator -accel-check` says it is usable,
# but a KVM-accelerated guest deadlocks before boot (nested
# virtualization in a container; qemu sits in futex waits with ~0 CPU
# time). Software emulation boots API 30 in about 4-5 minutes, so it is the
# default. Set FREESPEAK_TRUST_KVM=1 (e.g. a repo variable passed as env)
# on a host where KVM really works.
set -euo pipefail
kvm=0
if [[ "${FREESPEAK_TRUST_KVM:-0}" == "1" && -e /dev/kvm ]]; then
  if [[ ! -r /dev/kvm || ! -w /dev/kvm ]] && sudo -n true 2>/dev/null; then
    sudo chmod 666 /dev/kvm || true
  fi
  if [[ -r /dev/kvm && -w /dev/kvm ]]; then kvm=1; fi
fi
echo "KVM=$kvm"
echo "KVM=$kvm" >> "${GITHUB_ENV:-/dev/null}"
if [[ $kvm == 0 ]]; then
  echo "Using software emulation (set FREESPEAK_TRUST_KVM=1 where KVM is known to work)."
fi
