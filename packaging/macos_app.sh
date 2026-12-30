#!/usr/bin/env bash
# Makes both small apps of the installer for Macs with Apple silicon. It runs on a Mac.
#
#   bash packaging/macos_app.sh --programs <dir> --hex <hex-repo> --version <ver> --out <dir> [--trial yes]
#
# <dir> of --programs has hexrs-start and hexrs-setup-window. Produces in <out>:
#   HexRS.app                             the starter that the installer puts among the apps, a file of the list, see modules.json
#   HexRS-<version>-macos-arm64.dmg       "Install HexRS.app" with the installer, and its .sha256
#
# The installer must be the file that goes into the list too, so sign and pack exactly the one from --programs.
# The signature names nobody ("ad hoc"), unless SIGN_AS names a Developer ID in the keychain.
set -euo pipefail

PROGRAMS="" HEX="" VERSION="" OUT="" TRIAL=""
while [ $# -gt 0 ]; do
  case "$1" in
    --programs) PROGRAMS=$2 ;;
    --hex)      HEX=$2 ;;
    --version)  VERSION=$2 ;;
    --out)      OUT=$2 ;;
    --trial)    TRIAL=$2 ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
  shift 2
done
for need in PROGRAMS HEX VERSION OUT; do
  [ -n "${!need}" ] || { echo "missing option --$(echo "$need" | tr 'A-Z' 'a-z')" >&2; exit 1; }
done
SIGN_AS=${SIGN_AS:--}
more=()
[ "$SIGN_AS" = - ] || more=(--timestamp --options runtime)
sign() { codesign --force ${more[@]+"${more[@]}"} --sign "$SIGN_AS" "$@"; }

for program in hexrs-start hexrs-setup-window; do
  file="$PROGRAMS/$program"
  [ -f "$file" ] || { echo "missing program: $file" >&2; exit 1; }
  [ "$(lipo -archs "$file")" = arm64 ] || { echo "$program is for $(lipo -archs "$file")" >&2; exit 1; }
  ! grep -qFa "$HOME/" "$file" || { echo "$program has the folder $HOME in it" >&2; exit 1; }
  codesign --verify --strict "$file"
done
DMG="$OUT/HexRS-$VERSION-macos-arm64${TRIAL:+-trial}.dmg"
for made in "$DMG" "$OUT/HexRS.app"; do [ ! -e "$made" ] || { echo "$made already exists" >&2; exit 1; }; done
mkdir -p "$OUT"
STAGE=$(mktemp -d)
trap 'rm -rf -- "$STAGE"' EXIT

# An app with this program, name and identifier.
app() {
  local in="$1/Contents" program=$2 name=$3 identifier=$4
  mkdir -p "$in/MacOS" "$in/Resources"
  cp "$PROGRAMS/hexrs-start" "$in/MacOS/$program"
  chmod 0755 "$in/MacOS/$program"
  cp "$HEX/packaging/macos/Info.plist" "$in/Info.plist"
  cp "$HEX/assets/mark/hexrs.icns" "$in/Resources/HexRS.icns"
  plutil -replace CFBundleExecutable -string "$program" "$in/Info.plist"
  plutil -replace CFBundleName -string "$name" "$in/Info.plist"
  plutil -replace CFBundleDisplayName -string "$name" "$in/Info.plist"
  plutil -replace CFBundleIdentifier -string "$identifier" "$in/Info.plist"
}

# It stays the same file through all versions as long as nothing in it changes, so it names none. A version here would replace the app
# with each update, and macOS may ask before one app changes another.
app "$OUT/HexRS.app" HexRS HexRS games.horizon.hex
plutil -remove CFBundleShortVersionString "$OUT/HexRS.app/Contents/Info.plist"
plutil -replace CFBundleVersion -string 1 "$OUT/HexRS.app/Contents/Info.plist"

# The starter runs the installer beside it. As the main program of an app the installer would get another signature than in the list.
SETUP="$STAGE/image/Install HexRS.app"
app "$SETUP" "Install HexRS" "Install HexRS" games.horizon.hex.setup
plutil -remove CFBundleDocumentTypes "$SETUP/Contents/Info.plist"
for key in CFBundleShortVersionString CFBundleVersion; do plutil -replace "$key" -string "$VERSION" "$SETUP/Contents/Info.plist"; done
cp "$PROGRAMS/hexrs-setup-window" "$SETUP/Contents/MacOS/HexRS-Setup"
chmod 0755 "$SETUP/Contents/MacOS/HexRS-Setup"

for made in "$OUT/HexRS.app" "$SETUP"; do
  plutil -lint -s "$made/Contents/Info.plist"
  xattr -cr "$made"
  sign "$made"
  codesign --verify --strict --deep "$made"
done
cmp "$PROGRAMS/hexrs-setup-window" "$SETUP/Contents/MacOS/HexRS-Setup"
[ "$(cd "$OUT/HexRS.app" && find . -type f | LC_ALL=C sort | tr '\n' ' ')" = "./Contents/Info.plist ./Contents/MacOS/HexRS ./Contents/Resources/HexRS.icns ./Contents/_CodeSignature/CodeResources " ] || \
  { echo "HexRS.app has other files than the installer removes, see REMOVED in setup/src/system/macos.rs" >&2; exit 1; }

# Something that looks at new files, such as Spotlight, can hold the volume for a moment, and hdiutil gives up at once.
for try in 1 2 3 4 5; do
  hdiutil create -quiet -ov -volname "HexRS $VERSION" -srcfolder "$STAGE/image" -fs HFS+ -format UDZO -imagekey zlib-level=9 "$DMG" && break
  [ "$try" -lt 5 ] || { echo "hdiutil can't make $DMG" >&2; exit 1; }
  sleep 5
done
hdiutil verify -quiet "$DMG"
(cd "$OUT" && shasum -a 256 "$(basename "$DMG")" | tee "$(basename "$DMG").sha256")
