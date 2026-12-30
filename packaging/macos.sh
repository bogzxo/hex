#!/usr/bin/env bash
# Packs HexRS.app with everything in it for Macs with Apple silicon into a .dmg from finished release programs. It runs on a Mac.
# Up to 5.1 this was the download. Now it is only for macos_trial.sh, and the download has the installer, see macos_app.sh.
#
#   bash packaging/macos.sh \
#     --programs <dir> --hex <hex-repo> --licences <dir> --version <ver> --out <dir> \
#     [--web <dir>] [--trial yes]
#
# Produces <out>/HexRS-<version>-macos-arm64-app.dmg and its .sha256 checksum. A trial says so in its name. There is no .zip on purpose, Hex 4 would take one
# for its update.
#
# The signature names nobody ("ad hoc"), so macOS asks before the first start. With a Developer ID in the keychain,
# SIGN_AS="Developer ID Application: ..." signs with that one. The app isn't notarized either way.
set -euo pipefail

PROGRAMS="" HEX="" LICENCES="" VERSION="" OUT="" WEB="" TRIAL=""
while [ $# -gt 0 ]; do
  case "$1" in
    --programs) PROGRAMS=$2 ;;
    --hex)      HEX=$2 ;;
    --licences) LICENCES=$2 ;;
    --version)  VERSION=$2 ;;
    --out)      OUT=$2 ;;
    --web)      WEB=$2 ;;
    --trial)    TRIAL=$2 ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
  shift 2
done
for need in PROGRAMS HEX LICENCES VERSION OUT; do
  [ -n "${!need}" ] || { echo "missing option --$(echo "$need" | tr 'A-Z' 'a-z')" >&2; exit 1; }
done

ALL="hex-ide hidl horizon-player horizon-app"
SIGN_AS=${SIGN_AS:--}
for program in $ALL; do
  file="$PROGRAMS/$program"
  [ -f "$file" ] || { echo "missing program: $file" >&2; exit 1; }
  [ "$(lipo -archs "$file")" = arm64 ] || { echo "$program is for $(lipo -archs "$file")" >&2; exit 1; }
  ! grep -qFa "$HOME/" "$file" || { echo "$program has the folder $HOME in it" >&2; exit 1; }
  # Nothing that only the Mac that built it has, such as a library from Homebrew.
  foreign=$(otool -L "$file" | tail -n +2 | awk '{print $1}' | grep -vE '^(/usr/lib/|/System/Library/)' || true)
  [ -z "$foreign" ] || { echo "$program needs $foreign" >&2; exit 1; }
done
[ -f "$LICENCES/Crates.txt" ] || { echo "missing $LICENCES/Crates.txt" >&2; exit 1; }

DMG="$OUT/HexRS-$VERSION-macos-arm64-app${TRIAL:+-trial}.dmg"
[ ! -e "$DMG" ] || { echo "$DMG already exists" >&2; exit 1; }
mkdir -p "$OUT"
STAGE=$(mktemp -d)
trap 'rm -rf -- "$STAGE"' EXIT
APP="$STAGE/HexRS.app" IN="$STAGE/HexRS.app/Contents"
mkdir -p "$IN/MacOS" "$IN/Resources/Assets/hex" "$IN/Resources/skills" "$IN/Resources/licences" "$IN/Resources/bin"

# Only programs may be in MacOS. Everything else there would count as a program without a signature.
for program in $ALL; do
  cp "$PROGRAMS/$program" "$IN/MacOS/$program"
  chmod 0755 "$IN/MacOS/$program"
done

cp "$HEX/packaging/macos/Info.plist" "$IN/Info.plist"
for key in CFBundleShortVersionString CFBundleVersion; do plutil -replace "$key" -string "$VERSION" "$IN/Info.plist"; done
plutil -lint -s "$IN/Info.plist"
cp "$HEX/assets/mark/hexrs.icns" "$IN/Resources/HexRS.icns"

# From the commit, so that nothing of somebody's own work gets in.
git -C "$HEX" archive HEAD assets/extensions | tar -xf - -C "$IN/Resources/Assets/hex" --strip-components=1
git -C "$HEX" archive HEAD skills/hidl skills/horizon-games samples | tar -xf - -C "$IN/Resources"
cp -R "$LICENCES/." "$IN/Resources/licences/"
cp "$HEX/LICENSE" "$HEX/THIRD_PARTY.md" "$IN/Resources/"
git -C "$HEX" archive HEAD assets/grounds | tar -xf - -C "$IN/Resources" --strip-components=1
if [ -n "$WEB" ]; then mkdir -p "$IN/Resources/targets"; cp -R "$WEB" "$IN/Resources/targets/web"; fi

# `hex` and `hidl` for a terminal, for whoever puts this folder into PATH or a link to one of them.
# A program on macOS is told the path as it was written, and finds what lies in Resources only by one without dots.
for pair in hex=hex-ide hidl=hidl; do
  cat > "$IN/Resources/bin/${pair%=*}" <<SCRIPT
#!/bin/sh
self=\$0
while [ -L "\$self" ]; do
  to=\$(readlink "\$self")
  case \$to in /*) self=\$to ;; *) self=\$(dirname -- "\$self")/\$to ;; esac
done
here=\$(CDPATH= cd -- "\$(dirname -- "\$self")/../../MacOS" && pwd -P)
exec "\$here/${pair#*=}" "\$@"
SCRIPT
  chmod 0755 "$IN/Resources/bin/${pair%=*}"
done
for file in Assets/hex/extensions skills/hidl/SKILL.md skills/horizon-games/SKILL.md samples/README.md grounds/grass_color.jpg; do
  [ -e "$IN/Resources/$file" ] || { echo "missing in the app: $file" >&2; exit 1; }
done

# Every program first, then the app around them.
xattr -cr "$APP"
more=()
[ "$SIGN_AS" = - ] || more=(--timestamp --options runtime)
for program in hidl horizon-player horizon-app hex-ide; do
  codesign --force ${more[@]+"${more[@]}"} --sign "$SIGN_AS" "$IN/MacOS/$program"
done
codesign --force ${more[@]+"${more[@]}"} --sign "$SIGN_AS" "$APP"
codesign --verify --strict --deep "$APP"

ln -s /Applications "$STAGE/Applications"
# Something that looks at new files, such as Spotlight, can hold the volume for a moment, and hdiutil gives up at once.
for try in 1 2 3 4 5; do
  hdiutil create -quiet -ov -volname "HexRS $VERSION" -srcfolder "$STAGE" -fs HFS+ -format UDZO -imagekey zlib-level=9 "$DMG" && break
  [ "$try" -lt 5 ] || { echo "hdiutil can't make $DMG" >&2; exit 1; }
  sleep 5
done
hdiutil verify -quiet "$DMG"
(cd "$OUT" && shasum -a 256 "$(basename "$DMG")" | tee "$(basename "$DMG").sha256")
