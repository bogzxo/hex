#!/usr/bin/env bash
# Runs all tests of one of the three projects on Linux or macOS, as .github/workflows/macos.yml does.
#
#   bash packaging/tests.sh SOURCES hidl|horizon|hex
#
# SOURCES has hex, horizon and hidl side by side. It needs cargo-nextest. On Linux it wants a display, Xvfb is enough.
# packaging/tests_left_out.txt names the tests that a machine without a real graphics card, screen or person can't pass, each with
# the reason. Whoever has such a machine sets ALL_TESTS=1. ONLY is a regular expression for the names, to run a few tests once more.
set -euo pipefail
[ $# -eq 2 ] || { echo "Usage: bash packaging/tests.sh SOURCES hidl|horizon|hex" >&2; exit 1; }
S=$(cd "$1" && pwd -P) what=$2
case $what in
  hidl)    folder=$S/hidl/rust    more=() ;;
  horizon) folder=$S/horizon/rust more=(--features horizon/nanite,horizon/tool-controls) ;;
  hex)     folder=$S/hex          more=(--profile slow); export HEX_TEST_SLOW=1 ;;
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

limits=$(mktemp)
trap 'rm -f -- "$limits"' EXIT
# For Horizon, which has no limits of its own. A test that takes a minute hangs, the others go on. Those with a name here need longer
# without a graphics card, up to a minute on a fast computer, and get five minutes.
cat > "$limits" <<'LIMITS'
[profile.default]
fail-fast = false
slow-timeout = { period = "30s", terminate-after = 2 }
failure-output = "final"
final-status-level = "slow"

[[profile.default.overrides]]
filter = """
test(/^assets3d::tests::(large_arrays_change_one_after_the_other|bumps_go_into_the_roughness)/)
| test(/^a_figure_that_falls_is_as_it_was_in_every_tick/)
| test(/^components3d::ragdoll::tests::nobody_stays_on_their_knees/)
| test(/^scene3d::tests::quiet::a_frame_leaves_nothing_out/)
| test(/^the_games_of_the_skill_can_be_played/)
"""
slow-timeout = { period = "60s", terminate-after = 5 }
LIMITS
# One test of Horizon builds its crates for the browser.
if [ "$what" = horizon ]; then rustup target add wasm32-unknown-unknown; fi
cd "$folder"
cargo nextest run --locked --workspace ${more[@]+"${more[@]}"} --no-fail-fast --tool-config-file "limits:$limits" -E "$filter"
