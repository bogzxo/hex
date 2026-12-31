#!/usr/bin/env bash
# Builds programs of a release for a Mac with Apple silicon, on such a Mac or on one with an Intel processor.
#
#   bash packaging/macos_programs.sh SOURCES TARGET PROGRAMS [NAME ...]
#
# SOURCES has hex, horizon and hidl side by side, each clean at its commit of the release. TARGET is the folder for the builds, empty for
# a public release. PROGRAMS receives the programs. Without a NAME it builds all of them:
# hidl, horizon-app, horizon-player, hex-ide and the installer with its starters, hexrs-setup-window, hexrs-start and hexrs-start-window.
#
# PROFILE=fast builds in a fraction of the time, for a trial of the packages. Such programs are slow and never published.
set -euo pipefail
[ $# -ge 3 ] || { echo "Usage: bash packaging/macos_programs.sh SOURCES TARGET PROGRAMS [NAME ...]" >&2; exit 1; }
cross=()
case $(uname -sm) in
  "Darwin arm64") ;;
  "Darwin x86_64") rustup target add aarch64-apple-darwin; cross=(--target aarch64-apple-darwin) ;;
  *) echo "This needs a Mac" >&2; exit 1 ;;
esac
mkdir -p "$2" "$3"
S=$(cd "$1" && pwd -P) T=$(cd "$2" && pwd -P) P=$(cd "$3" && pwd -P) profile=${PROFILE:-release}
shift 3
[ $# -gt 0 ] || set -- hidl horizon-app horizon-player hex-ide hexrs-setup-window hexrs-start hexrs-start-window

export CARGO_TARGET_DIR="$T" CARGO_BUILD_INCREMENTAL=false
# The same number as LSMinimumSystemVersion in Info.plist.
MACOSX_DEPLOYMENT_TARGET=$(plutil -extract LSMinimumSystemVersion raw "$S/hex/packaging/macos/Info.plist")
export MACOSX_DEPLOYMENT_TARGET
export RUSTFLAGS="--remap-path-prefix=$S=src --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$(rustc --print sysroot)/lib/rustlib/src/rust=rust"
HEXRS_VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$S/hex/Cargo.toml" | head -1)
export HEXRS_VERSION
for repo in hex horizon hidl; do
  [ -z "$(git -C "$S/$repo" status --porcelain --untracked-files=no)" ] || { echo "$repo has uncommitted changes" >&2; exit 1; }
  echo "$repo $(git -C "$S/$repo" rev-parse HEAD)"
done

# HIDL and the installer have no profile of this name of their own.
small=(--config 'profile.fast.inherits="release"' --config profile.fast.lto=false --config profile.fast.codegen-units=16)
for name in "$@"; do
  more=()
  case $name in
    hidl)           folder=hidl/rust    more=(--package hidl-cli --config 'profile.fast.inherits="dev"' --config profile.fast.opt-level=1) ;;
    horizon-app)    folder=horizon/rust more=(--package horizon-app) ;;
    horizon-player) folder=horizon/rust more=(--package horizon --features scripting,nanite,assets,tools) ;;
    hex-ide)        folder=hex          more=(--package hex-ide) ;;
    hexrs-start|hexrs-start-window) folder=hex/setup more=("${small[@]}") ;;
    hexrs-setup-window) folder=hex/setup/window more=("${small[@]}") ;;
    *) echo "unknown program: $name" >&2; exit 1 ;;
  esac
  begun=$(date +%s)
  (cd "$S/$folder" && cargo build --profile "$profile" --locked ${cross[@]+"${cross[@]}"} --bin "$name" "${more[@]}")
  cp "$T/${cross[1]:+${cross[1]}/}$profile/$name" "$P/$name"
  echo "== $name built in $(($(date +%s) - begun)) s"
done
