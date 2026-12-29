#!/usr/bin/env bash
# Packs both downloads for macOS from the programs that macos_programs.sh has built. It runs on a Mac.
#
#   bash packaging/macos_pack.sh SOURCES PROGRAMS OUT
#
# OUT receives HexRS-<version>-macos-arm64.dmg and hidl-<version>-macos-arm64.tar.gz, each with its .sha256.
#
# WEB names a folder with the page for games in a browser. Without it the app has none.
# TRIAL=yes says trial in the names, for programs that aren't those of a release.
set -euo pipefail
[ $# -eq 3 ] || { echo "Usage: bash packaging/macos_pack.sh SOURCES PROGRAMS OUT" >&2; exit 1; }
mkdir -p "$3"
S=$(cd "$1" && pwd -P) P=$(cd "$2" && pwd -P) O=$(cd "$3" && pwd -P)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$S/hex/Cargo.toml" | head -1)
for program in hidl horizon-app horizon-player hex-ide; do
  chmod 0755 "$P/$program"
  codesign --force --sign "${SIGN_AS:--}" "$P/$program"
done

W=$(mktemp -d)
trap 'rm -rf -- "$W"' EXIT
python3 "$S/hex/packaging/licences.py" --hex "$S/hex" --horizon "$S/horizon" --hidl "$S/hidl" --target aarch64-apple-darwin --out "$W/licences"
bash "$S/hex/packaging/macos.sh" --programs "$P" --hex "$S/hex" --licences "$W/licences" --version "$version" --out "$O" \
  ${WEB:+--web "$WEB"} ${TRIAL:+--trial "$TRIAL"}
python3 "$S/hex/packaging/hidl_alone.py" --programs "$P" --licences "$W/licences" --version "$version" --platform macos-arm64 --out "$O" ${TRIAL:+--trial}
