#!/usr/bin/env bash
# Builds the four Linux x86-64 release programs (--release --locked) and packs both downloads.
#
#   bash packaging/linux_build.sh SOURCES TARGET PROGRAMS WEB OUT
#
# SOURCES has hex, horizon and hidl side by side, each clean at its release commit.
# TARGET is the cargo target directory (empty for a public release).
# PROGRAMS receives hex-ide, hidl, horizon-player and horizon-app.
# WEB is the page for games in a browser, targets/web of the Windows release.
# OUT receives HexRS-<version>-linux-x64.tar.gz and hidl-<version>-linux-x64.tar.gz, each with its .sha256.
# Run on Ubuntu 22.04 (glibc 2.35) so the binaries run on older and newer distributions alike.
set -euo pipefail
unset SCCACHE_BASEDIRS SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS

[ $# -eq 5 ] || { echo "Usage: bash packaging/linux_build.sh SOURCES TARGET PROGRAMS WEB OUT" >&2; exit 1; }
S=$(CDPATH= cd -- "$1" && pwd)
T=$2
P=$3
W=$4
O=$5
[ -s "$W/horizon-page_bg.wasm" ] || { echo "$W has no page" >&2; exit 1; }

export CARGO_TARGET_DIR="$T"
export CARGO_BUILD_INCREMENTAL=false
export CARGO_TERM_COLOR=never
export RUSTFLAGS="--remap-path-prefix=$S=src --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$(rustc --print sysroot)/lib/rustlib/src/rust=rust"

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$S/hex/Cargo.toml" | tr -d '\r' | head -1)
export HEXRS_VERSION="$version"

for repo in hex horizon hidl; do
  [ -z "$(git -C "$S/$repo" status --porcelain --untracked-files=no)" ] || {
    echo "$repo has uncommitted changes" >&2
    exit 1
  }
  echo "$repo $(git -C "$S/$repo" rev-parse HEAD)"
done

mkdir -p "$T" "$P" "$O"
begun=$(date +%s)

build_one() {
  local folder=$1 t0
  shift
  t0=$(date +%s)
  (cd "$S/$folder" && cargo build --offline --release --locked -j 4 "$@")
  echo "== $folder built in $(( $(date +%s) - t0 )) s"
}

build_one hidl/rust --package hidl-cli --bin hidl
build_one horizon/rust --package horizon-app --bin horizon-app
build_one horizon/rust --package horizon --bin horizon-player --features scripting,nanite,assets,tools
build_one hex --package hex-ide --bin hex-ide

for bin in hidl horizon-app horizon-player hex-ide; do
  [ -f "$T/release/$bin" ] || { echo "missing built binary: $T/release/$bin" >&2; exit 1; }
  [ "$(stat -c %Y "$T/release/$bin")" -ge "$begun" ] || { echo "$bin is older than this build" >&2; exit 1; }
  cp "$T/release/$bin" "$P/$bin"
  chmod 0755 "$P/$bin"
done

LICENCES=$(mktemp -d)
cleanup() { [ -n "$LICENCES" ] && [ -d "$LICENCES" ] && find "$LICENCES" -mindepth 1 -delete && rmdir "$LICENCES"; }
trap cleanup EXIT
python3 "$S/hex/packaging/licences.py" \
  --hex "$S/hex" --horizon "$S/horizon" --hidl "$S/hidl" \
  --target x86_64-unknown-linux-gnu --offline --out "$LICENCES"

bash "$S/hex/packaging/linux.sh" \
  --programs "$P" \
  --hex "$S/hex" --horizon "$S/horizon" --hidl "$S/hidl" \
  --licences "$LICENCES" --web "$W" --version "$version" --out "$O"
python3 "$S/hex/packaging/hidl_alone.py" --programs "$P" --licences "$LICENCES" --version "$version" --platform linux-x64 --out "$O"
