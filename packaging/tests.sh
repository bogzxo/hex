#!/usr/bin/env bash
# Runs all tests of one of the three projects, or of the installer of Hex, on Linux or macOS, as .github/workflows/macos.yml does.
#
#   bash packaging/tests.sh SOURCES hidl|horizon|hex|installer
#
# SOURCES has hex, horizon and hidl side by side. It needs cargo-nextest. On Linux it wants a display, Xvfb is enough.
# packaging/tests_left_out.txt names the tests that a machine without a real graphics card, screen or person can't pass, each with
# the reason. Whoever has such a machine sets ALL_TESTS=1. ONLY is a regular expression for the names, to run a few tests once more.
set -euo pipefail
[ $# -eq 2 ] || { echo "Usage: bash packaging/tests.sh SOURCES hidl|horizon|hex|installer" >&2; exit 1; }
S=$(cd "$1" && pwd -P) what=$2
case $what in
  hidl)      folders=("$S/hidl/rust")    more=() ;;
  horizon)   folders=("$S/horizon/rust") more=(--features horizon/nanite,horizon/tool-controls) ;;
  hex)       folders=("$S/hex")          more=(--profile slow); export HEX_TEST_SLOW=1 ;;
  # Its window is a workspace of its own. The feature has the keys of a test and a stand-in for the system, so nothing is really installed.
  installer) folders=("$S/hex/setup" "$S/hex/setup/window") more=(--features testing) ;;
  *) echo "unknown project: $what" >&2; exit 1 ;;
esac
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$S/target}" HORIZON_WINDOW=background HORIZON_AUDIO=off
# The settings of whoever runs this stay out of it.
HEX_RUST_DATA_DIR=$(mktemp -d)
export HEX_RUST_DATA_DIR

# A few tests of Hex start the finished programs.
if [ "$what" = hex ]; then
  build() { (cd "$S/$1" && shift && cargo build --locked --profile fast "$@"); }
  build hidl/rust --package hidl-cli --bin hidl --config 'profile.fast.inherits="dev"' --config profile.fast.opt-level=1
  build horizon/rust --package horizon --bin horizon-player --features nanite
  build horizon/rust --package horizon-app --bin horizon-app
  build hex --package hex-ide --bin hex-ide
  export HEX_TEST_PROGRAMS="$S/test_programs"
  mkdir -p "$HEX_TEST_PROGRAMS"
  for program in hidl horizon-player horizon-app hex-ide; do cp "$CARGO_TARGET_DIR/fast/$program" "$HEX_TEST_PROGRAMS/"; done
  # Those in `tests` take the `hidl` beside the program they start.
  mkdir -p "$CARGO_TARGET_DIR/debug"
  cp "$CARGO_TARGET_DIR/fast/hidl" "$CARGO_TARGET_DIR/debug/"
  mkdir -p "$HEX_TEST_PROGRAMS/Assets/hex"
  cp -R "$S/hex/skills" "$HEX_TEST_PROGRAMS/"
  cp -R "$S/hex/assets/extensions" "$HEX_TEST_PROGRAMS/Assets/hex/"
fi

# Each line: system, project, name of the test or how names begin, reason.
filter="all()"
if [ -z "${ALL_TESTS:-}" ]; then
  while read -r system project test why; do
    case $system in "" | "#"*) continue ;; esac
    [ -n "$why" ] || { echo "$test is left out without a reason" >&2; exit 1; }
    [ "$system" = "$(uname -s)" ] && [ "$project" = "$what" ] || continue
    echo "left out: $test ($why)"
    filter="$filter - test(/^$test/)"
  done < "$S/hex/packaging/tests_left_out.txt"
fi

[ -z "${ONLY:-}" ] || filter="($filter) & test(/$ONLY/)"

# One test of Horizon builds its crates for the browser.
if [ "$what" = horizon ]; then rustup target add wasm32-unknown-unknown; fi
# A red test in the first folder doesn't keep the tests of the next from running. nextest ends with 4 if a
# folder has no test. With ONLY that is a fault only if no folder has one, without it always.
failed=0 empty=0
for folder in "${folders[@]}"; do
  cd "$folder"
  code=0
  cargo nextest run --locked --workspace ${more[@]+"${more[@]}"} --no-fail-fast --tool-config-file "limits:$S/hex/packaging/test_limits.toml" -E "$filter" || code=$?
  case $code in
    0) ;;
    4) if [ -n "${ONLY:-}" ]; then empty=$((empty + 1)); else failed=4; fi ;;
    *) failed=$code ;;
  esac
done
[ "$empty" -lt "${#folders[@]}" ] || failed=4
exit "$failed"
