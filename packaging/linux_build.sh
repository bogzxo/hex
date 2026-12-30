#!/usr/bin/env bash
# Builds the Linux x86-64 release programs (--release --locked) and packs HIDL alone and what the installer brings.
#
#   bash packaging/linux_build.sh SOURCES TARGET PROGRAMS WEB OUT
#
# SOURCES has hex, horizon and hidl side by side, each clean at its release commit.
# TARGET is the cargo target directory (empty for a public release).
# PROGRAMS receives hex-ide, hidl, horizon-player, horizon-app, and the installer with its starters.
# WEB is the page for games in a browser, targets/web of the Windows release.
# OUT receives, each with its .sha256:
#   hidl-<version>-linux-x64.tar.gz         HIDL alone
#   HexRS-<version>-linux-x64-files.tar     what `hexrs-pack list --platform linux-x64` takes from here: the programs and the licences.
#                                           The rest of --files is the same on every system, and `hexrs-pack finish` makes the downloads
#   HexRS-<version>-linux-x64-folder.tar.gz Hex as one folder, for trials without a signed list. It is never published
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
build_one hex/setup --bin hexrs-start --bin hexrs-start-window
build_one hex/setup/window --bin hexrs-setup-window

programs=(hidl horizon-app horizon-player hex-ide hexrs-start hexrs-start-window hexrs-setup-window)
for bin in "${programs[@]}"; do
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

files="HexRS-$version-linux-x64-files.tar"
tar cf "$O/$files" -C "$LICENCES/.." --transform "s,^$(basename "$LICENCES"),licences," "$(basename "$LICENCES")" -C "$P" "${programs[@]}"
(cd "$O" && sha256sum "$files" | tee "$files.sha256")
