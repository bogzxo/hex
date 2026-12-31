#!/usr/bin/env bash
# Packs both downloads for macOS from the programs that macos_programs.sh has built. It runs on a Mac.
#
#   bash packaging/macos_pack.sh SOURCES PROGRAMS OUT
#
# OUT receives, each with its .sha256:
#   hidl-<version>-macos-arm64.tar.gz                HIDL alone
#   installer/HexRS-<version>-macos-arm64.dmg        the image with the installer
#   installer/HexRS-<version>-macos-arm64-files.tar  what `hexrs-pack list --platform macos-arm64` takes from a Mac: the programs, the
#                                                    starter app and the licences. The rest of --files is the same on every system
#   HexRS-<version>-macos-arm64-app.dmg              Hex as one whole app, only for macos_trial.sh. It is never published
#
# WEB names a folder with the page for games in a browser. Without it the app has none.
# TRIAL=yes says trial in the names, for programs that aren't those of a release.
set -euo pipefail
[ $# -eq 3 ] || { echo "Usage: bash packaging/macos_pack.sh SOURCES PROGRAMS OUT" >&2; exit 1; }
mkdir -p "$3"
S=$(cd "$1" && pwd -P) P=$(cd "$2" && pwd -P) O=$(cd "$3" && pwd -P)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$S/hex/Cargo.toml" | head -1)
for program in hidl horizon-app horizon-player hex-ide hexrs-setup-window hexrs-start hexrs-start-window; do
  chmod 0755 "$P/$program"
  codesign --force --sign "${SIGN_AS:--}" "$P/$program"
done

W=$(mktemp -d)
trap 'rm -rf -- "$W"' EXIT
python3 "$S/hex/packaging/licences.py" --hex "$S/hex" --horizon "$S/horizon" --hidl "$S/hidl" --target aarch64-apple-darwin --out "$W/licences"
bash "$S/hex/packaging/macos.sh" --programs "$P" --hex "$S/hex" --licences "$W/licences" --version "$version" --out "$O" \
  ${WEB:+--web "$WEB"} ${TRIAL:+--trial "$TRIAL"}
python3 "$S/hex/packaging/hidl_alone.py" --programs "$P" --licences "$W/licences" --version "$version" --platform macos-arm64 --out "$O" ${TRIAL:+--trial}

# The files keep the rights and the signatures that they have here.
bash "$S/hex/packaging/macos_app.sh" --programs "$P" --hex "$S/hex" --version "$version" --out "$O/installer" ${TRIAL:+--trial "$TRIAL"}
mkdir "$W/files"
mv "$O/installer/HexRS.app" "$W/licences" "$W/files/"
cp "$P"/{hidl,horizon-app,horizon-player,hex-ide,hexrs-setup-window,hexrs-start,hexrs-start-window} "$W/files/"
files="HexRS-$version-macos-arm64${TRIAL:+-trial}-files.tar"
COPYFILE_DISABLE=1 tar cf "$O/installer/$files" -C "$W/files" .
(cd "$O/installer" && shasum -a 256 "$files" | tee "$files.sha256")
