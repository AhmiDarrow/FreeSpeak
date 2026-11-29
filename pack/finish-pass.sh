#!/usr/bin/env bash
# The RemedyUI port's finish pass, one command, one step at a time:
#
#   1. the full FreeSpeak test suite (every crate, every target)
#   2. lang/template.flang regenerated from the source (FREESPEAK_WRITE_LANG_TEMPLATE=1)
#   3. the picture tour in the real window (`freespeak --shot-tour`): dark and light, English
#      and Spanish, and dark English at the narrowest window (960x600), into
#      port-evidence/after/<skin>-<lang>[-narrow-960x600]/
#   4. the accessibility audit of every screen, wide and narrow (tests/a11y.rs)
#
# Run it from Git Bash on Windows (or a Linux shell) in a desktop session: the tour opens a
# real window. Every step runs even when an earlier one fails; a summary and each step's log
# (target/finish-pass/) come at the end, and the exit code says whether all passed.
#
#   pack/finish-pass.sh [REMEDYUI_DIR]
#
# REMEDYUI_DIR is the RemedyUI checkout holding the combined engine branch the port builds
# against (default: ../RemedyUI-wt/freespeak-int beside Projects/). The path dependencies point
# there while the pass runs and are put back when it ends, however it ends.
#
# The tour's throwaway data goes to target/finish-pass/tour-data, given as a relative path so
# Settings shows only that (nothing about the computer); it is deleted at the end.
# Resources: CARGO_BUILD_JOBS=6, tests with --test-threads=4, one command at a time.

set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
ENGINE="${1:-$ROOT/../RemedyUI-wt/freespeak-int}"
ENGINE="$(cd "$ENGINE" && pwd)" || { echo "no RemedyUI checkout at ${1:-../RemedyUI-wt/freespeak-int}"; exit 2; }
[ -d "$ENGINE/crates/remedy-ui" ] || { echo "$ENGINE is not a RemedyUI checkout"; exit 2; }

export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}"
LOGS="$ROOT/target/finish-pass"
mkdir -p "$LOGS"
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) EXE="target/debug/freespeak.exe" ;;
  *) EXE="target/debug/freespeak" ;;
esac
# Relative to the repository, where the tour runs.
export FREESPEAK_TOUR_DATA="target/finish-pass/tour-data"
rm -rf "$FREESPEAK_TOUR_DATA"
mkdir -p "$FREESPEAK_TOUR_DATA"

# Point the RemedyUI path dependencies at the engine checkout for the pass, and back after.
# Every crate that depends on RemedyUI by path (freespeak-ui, -cli, -video, ...).
MANIFESTS="$(grep -lF '../../../RemedyUI/crates/' crates/*/Cargo.toml)"
for m in $MANIFESTS; do cp "$m" "$LOGS/$(echo "$m" | tr '/' '_').orig"; done
restore() {
  for m in $MANIFESTS; do cp "$LOGS/$(echo "$m" | tr '/' '_').orig" "$m"; done
  rm -rf "$ROOT/$FREESPEAK_TOUR_DATA"
}
trap restore EXIT
REL="$(realpath --relative-to="$ROOT/crates/freespeak-ui" "$ENGINE/crates")"
for m in $MANIFESTS; do
  sed -i "s#\.\./\.\./\.\./RemedyUI/crates/#$REL/#g" "$m"
done

RESULTS=()
step() {
  local name="$1"; shift
  local log="$LOGS/$name.log"
  echo "== $name"
  local start=$SECONDS
  if "$@" >"$log" 2>&1; then
    RESULTS+=("PASS  $name ($((SECONDS - start)) s)")
  else
    RESULTS+=("FAIL  $name ($((SECONDS - start)) s): $log")
    tail -n 30 "$log"
  fi
}

# 1. Every test of every crate.
step tests cargo test --workspace --offline -- --test-threads=4

# 2. The language template, written from the source, then checked again.
step lang-template env FREESPEAK_WRITE_LANG_TEMPLATE=1 \
  cargo test -p freespeak-ui --offline --lib the_template_lists_every_text_the_app_can_show -- --test-threads=4

# 3. The picture tour in the real window, one run at a time.
step build-freespeak cargo build -p freespeak-cli --bin freespeak --offline
tour() {
  local skin="$1" lang="$2" size="${3:-}"
  local out="port-evidence/after/$skin-$lang${size:+-narrow-$size}"
  rm -rf "$out"
  if [ -n "$size" ]; then
    FREESPEAK_TOUR_SKIN="$skin" FREESPEAK_TOUR_LANG="$lang" FREESPEAK_TOUR_SIZE="$size" "$EXE" --shot-tour --out "$out"
  else
    FREESPEAK_TOUR_SKIN="$skin" FREESPEAK_TOUR_LANG="$lang" "$EXE" --shot-tour --out "$out"
  fi
  # Every screen of the egui tour, and a picture for every built-in skin.
  local n
  n=$(find "$out" -name '*.png' | wc -l)
  echo "$n pictures in $out"
  [ "$n" -ge 40 ]
}
step tour-dark-en tour dark en
step tour-dark-es tour dark es
step tour-light-en tour light en
step tour-light-es tour light es
step tour-dark-en-narrow tour dark en 960x600

# 4. The accessibility audit, wide and narrow.
step a11y cargo test -p freespeak-ui --offline --test a11y -- --test-threads=4

echo
echo "Finish pass, $(date):"
failed=0
for r in "${RESULTS[@]}"; do
  echo "  $r"
  case "$r" in FAIL*) failed=1 ;; esac
done
echo "Logs: $LOGS. lang/template.flang and port-evidence/after/ may have changed: review and commit them."
exit $failed
