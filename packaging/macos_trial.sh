#!/usr/bin/env bash
# Tries the finished packages for macOS as somebody would who has downloaded them, in a home folder of its own.
#
#   bash packaging/macos_trial.sh PACKAGES HEX SHOTS
#
# PACKAGES has the .dmg of Hex and the .tar.gz of HIDL with their checksums, HEX is the repository with
# Horizon beside it, SHOTS receives the screenshots.
# It ends with an error if anything is red, and tries the rest nevertheless.
set -uo pipefail
[ $# -eq 3 ] || { echo "Usage: bash packaging/macos_trial.sh PACKAGES HEX SHOTS" >&2; exit 1; }
mkdir -p "$3"
packages=$(cd "$1" && pwd -P) hex=$(cd "$2" && pwd -P) shots=$(cd "$3" && pwd -P)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$hex/Cargo.toml" | head -1)
W=$(mktemp -d) red=0
disk="$W/disk"
# Those of a trial have another name.
image=$(ls "$packages/HexRS-$version-macos-arm64"*.dmg) archive=$(ls "$packages/hidl-$version-macos-arm64"*.tar.gz)
alone=$(basename "$archive" .tar.gz)
trap 'hdiutil detach -quiet "$disk" 2> /dev/null; rm -rf -- "$W"' EXIT
ok() {
  local what=$1
  shift
  if "$@" > "$W/said.txt" 2>&1; then echo "ok    $what"; else echo "RED   $what"; tail -20 "$W/said.txt" | sed 's/^/      /'; red=1; fi
}

echo "macOS $(sw_vers -productVersion)"
(cd "$packages" && ok "the checksums fit" shasum -a 256 -c ./*.sha256)

# The app, dragged into a folder with a space in its name, for somebody who has settings already.
home="$W/home of a person" there="$W/Applications of a person"
kept="$home/Library/Application Support/HexRS"
mkdir -p "$disk" "$there" "$kept/history" "$home/bin"
echo old > "$kept/history/a"
ok "the disk image opens" hdiutil attach -readonly -nobrowse -mountpoint "$disk" "$image"
cp -R "$disk/HexRS.app" "$there/"
ok "every file is the one of the image" diff -r "$disk/HexRS.app" "$there/HexRS.app"
app="$there/HexRS.app/Contents"
ok "the signature holds" codesign --verify --strict --deep --verbose=2 "$there/HexRS.app"
ok "Info.plist is valid" plutil -lint "$app/Info.plist"
least=$(plutil -extract LSMinimumSystemVersion raw "$app/Info.plist")
for program in "$app"/MacOS/*; do
  needs() { [ "$(vtool -show-build "$program" | awk '$1 == "minos" { print $2 }')" = "$least" ]; }
  ok "$(basename "$program") needs macOS $least like the app" needs
done
echo "Gatekeeper says: $(spctl --assess --verbose "$there/HexRS.app" 2>&1 | tr '\n' ' ')"

person() { env -i HOME="$home" USER="$USER" TMPDIR="$W" LANG=en_US.UTF-8 PATH="$path" HORIZON_AUDIO=off HEX_NO_SINGLE_INSTANCE=1 "$@"; }
is_version() { [ "$(person hidl --version)" = "hidl $version" ]; }
# The app has both skills and HIDL alone has its own, whole, and the command prints each.
has_skill() {
  local folder name names="hidl horizon-games"
  [ "$where" = app ] || names=hidl
  folder=$(person hidl skill) || return 1
  [ "$(ls "$folder" | tr '\n' ' ')" = "$names " ] || { ls "$folder"; return 1; }
  for name in $names; do
    if [ "$(person hidl skill "$name")" != "$(cat "$folder/$name/SKILL.md")" ] || [ "$(ls "$folder/$name/references" | wc -l)" -le 10 ]; then
      echo "the skill $name isn't whole"
      return 1
    fi
  done
}
in_project() { (cd "$W/$where/Shelf" && person "$@"); }

try_hidl() {
  mkdir -p "$W/$where"
  ok "$where: hidl by its command" is_version
  ok "$where: hidl skill" has_skill
  (cd "$W/$where" && ok "$where: hidl new" person hidl new Shelf)
  ok "$where: hidl check" in_project hidl check .
  ok "$where: hidl test" in_project hidl test .
  ok "$where: hidl run" in_project hidl run .
  ok "$where: hidl build" in_project hidl build . -o shelf
  ok "$where: what it built runs" in_project ./shelf
}

where=app path="$app/Resources/bin:/usr/bin:/bin"
try_hidl
ln -s "$app/Resources/bin/hidl" "$home/bin/hidl"
path="$home/bin:/usr/bin:/bin"
ok "app: hidl through a link" is_version

tar xzf "$archive" -C "$W"
where=alone path="$W/$alone:/usr/bin:/bin"
try_hidl
ok "alone: hidl is signed" codesign --verify --strict "$W/$alone/hidl"

# The same download from a browser, which marks every file. A blocked program can wait for an answer in a window, so it gets 20 seconds.
# What macOS does with it is only told, since a machine can have Gatekeeper switched off.
echo "Gatekeeper: $(spctl --status 2>&1)"
marked="$W/marked/$alone"
mkdir "$W/marked"
tar xzf "$archive" -C "$W/marked"
find "$marked" -type f -exec xattr -w com.apple.quarantine "0083;$(printf %x "$(date +%s)");Safari;" {} +
path="$marked:/usr/bin:/bin"
person hidl --version > "$W/marked.txt" 2>&1 &
marked_id=$! left=20
while kill -0 "$marked_id" 2> /dev/null && [ "$left" -gt 0 ]; do left=$((left - 1)); sleep 1; done
if kill -9 "$marked_id" 2> /dev/null; then echo "from a browser: hidl waits, blocked"; fi
if wait "$marked_id" 2> /dev/null; then echo "from a browser: hidl starts"; else echo "from a browser: hidl doesn't start, $(tr '\n' ' ' < "$W/marked.txt")"; fi
ok "from a browser: the mark can be taken off" xattr -dr com.apple.quarantine "$marked"
ok "from a browser: hidl starts without the mark" is_version

# Hex itself. Each start draws its window into a file and ends by itself.
path="$app/Resources/bin:/usr/bin:/bin"
refused="Graphics device error|Shader translation error|Validation Error|Internal error in ShaderStages|ERROR (wgpu|naga)"
refused="$refused|rejected this frame|Can't render this frame|failed to create|panicked at"
# With `every` set there is a screenshot after every so many seconds until then, name_000.png and so on.
show() {
  local name=$1 after=$2 when=$2 last=$shots/$1.png
  shift 2
  if [ -n "${every:-}" ]; then
    when="$every+$((after / every))x$every"
    last=$(printf '%s/%s_%03d.png' "$shots" "$name" $((after / every - 1)))
  fi
  person env HORIZON_SCREENSHOT="$shots/$name.png@$when" HORIZON_QUIT_AFTER="$((after + 5))" HORIZON_WINDOW_SIZE=1600x1000 \
    hex --window "$@" > "$shots/$name.txt" 2>&1 &
  local hex_id=$! left=$((after + 90))
  while kill -0 "$hex_id" 2> /dev/null; do
    [ "$left" -gt 0 ] || { kill "$hex_id"; echo "Hex doesn't end by itself"; return 1; }
    left=$((left - 1))
    sleep 1
  done
  wait "$hex_id" || { echo "Hex ended with $?"; tail -20 "$shots/$name.txt"; return 1; }
  [ -s "$last" ] || { echo "no screenshot"; tail -20 "$shots/$name.txt"; return 1; }
  # Hex goes on without what the graphics device refuses, so only the log tells.
  if grep -aE "$refused" "$shots/$name.txt" > "$W/refused.txt"; then cut -c1-300 "$W/refused.txt" | tail -20; return 1; fi
}
mkdir -p "$W/projects"
cp -R "$hex/samples/super_solstice" "$W/projects/platformer"
cp -R "$W/app/Shelf" "$W/projects/Shelf"
ok "Hex shows its start screen" show start 8
ok "Hex opens a file" show file 8 --folder "$W/projects/Shelf" --open "$W/projects/Shelf/scripts/Main.hor"
ok "Hex opens a 2D game" show game 15 --face engine --folder "$W/projects/platformer"
cp -R "$hex/../horizon/rust/tests/markers3d_fixture" "$W/projects/scene"
# The test it comes from has no sound for the birds, which Hex would show as an error.
mkdir -p "$W/projects/scene/assets/audio"
python3 -c 'import sys, wave
with wave.open(sys.argv[1], "wb") as to: to.setparams((1, 2, 44100, 0, "NONE", "")); to.writeframes(bytes(88200))' "$W/projects/scene/assets/audio/birds.wav"
# A Mac without a graphics card of its own compiles the shaders for minutes at the first start. The screenshots tell how long.
every=5 ok "Hex opens a 3D scene" show scene 300 --face engine --folder "$W/projects/scene" --open "$W/projects/scene/scenes/Main.scene.hor"
starts_from_finder() { open -n -W -g --env HOME="$home" --env HORIZON_QUIT_AFTER=6 --env HORIZON_AUDIO=off "$there/HexRS.app"; }
ok "Hex starts as the Finder starts it" starts_from_finder

rm -rf -- "$there/HexRS.app"
ok "settings and history stay after the app is deleted" test -f "$kept/history/a"
exit "$red"
