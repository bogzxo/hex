#!/usr/bin/env bash
# Packs Hex for Linux x86-64 as one folder from finished release binaries.
# Up to 5.1 this was the download. Now it is only for trials, and the download has the installer, see hexrs-pack.
#
#   bash packaging/linux.sh \
#     --programs <dir> --hex <hex-repo> --horizon <horizon-repo> --hidl <hidl-repo> \
#     --licences <dir> --web <dir> --version <ver> --out <dir> \
#     [--max-glibc 2.35] [--trial yes]
#
# --web is the page for games in a browser, targets/web of the Windows release. The sample games and the terrain textures come
# from the commit of Hex. The archive has every module.
#
# Produces <out>/HexRS-<version>-linux-x64-folder.tar.gz and its .sha256 checksum. A trial takes programs with folders of
# whoever built them, and says trial in its name.
set -euo pipefail

PROGRAMS=""
HEX=""
HORIZON=""
HIDL=""
LICENCES=""
VERSION=""
OUT=""
WEB=""
MAX_GLIBC="2.35"
TRIAL=""

while [ $# -gt 0 ]; do
  case "$1" in
    --programs)  PROGRAMS=$2; shift 2 ;;
    --hex)       HEX=$2; shift 2 ;;
    --horizon)   HORIZON=$2; shift 2 ;;
    --hidl)      HIDL=$2; shift 2 ;;
    --licences)  LICENCES=$2; shift 2 ;;
    --version)   VERSION=$2; shift 2 ;;
    --out)       OUT=$2; shift 2 ;;
    --web)       WEB=$2; shift 2 ;;
    --max-glibc) MAX_GLIBC=$2; shift 2 ;;
    --trial)     TRIAL=$2; shift 2 ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
done

for req in PROGRAMS HEX HORIZON HIDL LICENCES WEB VERSION OUT; do
  [ -n "${!req}" ] || { echo "missing required option --$(echo "$req" | tr 'A-Z' 'a-z')" >&2; exit 1; }
done

for bin in hex-ide hidl horizon-player horizon-app; do
  [ -f "$PROGRAMS/$bin" ] || { echo "missing binary: $PROGRAMS/$bin" >&2; exit 1; }
done
[ -f "$LICENCES/Crates.txt" ] || { echo "missing $LICENCES/Crates.txt" >&2; exit 1; }
[ -f "$HEX/assets/mark/mark.svg" ] || { echo "missing $HEX/assets/mark/mark.svg" >&2; exit 1; }
[ -f "$HEX/LICENSE" ] || { echo "missing $HEX/LICENSE" >&2; exit 1; }
[ -f "$HEX/THIRD_PARTY.md" ] || { echo "missing $HEX/THIRD_PARTY.md" >&2; exit 1; }
for skill in hidl horizon-games; do
  [ -f "$HEX/skills/$skill/SKILL.md" ] || { echo "missing skill $HEX/skills/$skill/SKILL.md" >&2; exit 1; }
done

# Verify binaries: ELF x86-64, no leaked build paths, and glibc <= MAX_GLIBC.
for bin in hex-ide hidl horizon-player horizon-app; do
  path="$PROGRAMS/$bin"
  if command -v objdump >/dev/null 2>&1; then
    max_found=$(objdump -T "$path" 2>/dev/null | grep -oE 'GLIBC_[0-9]+\.[0-9]+' | sed 's/GLIBC_//' | sort -V | tail -1 || true)
    if [ -n "$max_found" ]; then
      echo "$bin: max GLIBC $max_found"
      highest=$(printf '%s\n%s\n' "$MAX_GLIBC" "$max_found" | sort -V | tail -1)
      if [ "$highest" != "$MAX_GLIBC" ]; then
        echo "$bin requires GLIBC $max_found, newer than allowed $MAX_GLIBC" >&2
        exit 1
      fi
    fi
  fi
  if grep -qFa "$HOME/" "$path"; then
    echo "$bin has the folder $HOME in it" >&2
    [ -n "$TRIAL" ] || exit 1
  fi
done

mkdir -p "$OUT"
STAGE_PARENT=$(mktemp -d)
cleanup() { [ -n "$STAGE_PARENT" ] && [ -d "$STAGE_PARENT" ] && find "$STAGE_PARENT" -mindepth 1 -delete && rmdir "$STAGE_PARENT"; }
trap cleanup EXIT

NAME="HexRS-${VERSION}-linux-x64-folder${TRIAL:+-trial}"
STAGE="$STAGE_PARENT/$NAME"
mkdir -p "$STAGE/Assets/hex" "$STAGE/share" "$STAGE/skills" "$STAGE/licences"

for bin in hex-ide hidl horizon-player horizon-app; do
  cp "$PROGRAMS/$bin" "$STAGE/$bin"
  chmod 0755 "$STAGE/$bin"
done

# Bundled extensions from clean git tree (matches Windows packaging).
git -C "$HEX" archive HEAD assets/extensions | tar -xf - -C "$STAGE/Assets/hex" --strip-components=1

# Icon for FreeDesktop start menu and window matching.
cp "$HEX/assets/mark/mark.svg" "$STAGE/share/hex-ide.svg"

# Both skills beside hex-ide.
for skill in hidl horizon-games; do
  cp -r "$HEX/skills/$skill" "$STAGE/skills/$skill"
done

# Licences and third-party notices.
cp -r "$LICENCES/." "$STAGE/licences/"
cp "$HEX/LICENSE" "$STAGE/LICENSE"
cp "$HEX/THIRD_PARTY.md" "$STAGE/THIRD_PARTY.md"

# The other modules: sample games and terrain textures from the commit, and the page. A missing one ends the packing.
git -C "$HEX" archive HEAD samples | tar -xf - -C "$STAGE"
git -C "$HEX" archive HEAD assets/grounds | tar -xf - -C "$STAGE" --strip-components=1
mkdir -p "$STAGE/targets/web"
cp -r --no-preserve=mode "$WEB/." "$STAGE/targets/web/"
for file in samples/super_solstice/project.hor samples/rad_horizon_racer/project.hor samples/solstice_dungeon/project.hor grounds/SOURCES.md \
  targets/web/game.html targets/web/horizon-page.js targets/web/horizon-page_bg.wasm; do
  [ -s "$STAGE/$file" ] || { echo "missing in the archive: $file" >&2; exit 1; }
done
[ "$(find "$STAGE/grounds" -name '*.jpg' -size +0 | wc -l)" = 16 ] || { echo "the terrain textures aren't complete" >&2; exit 1; }

# Installs for one user. It deletes only what this list names, and the list comes last, when everything else is there.
cp "$HEX/packaging/linux_install.sh" "$STAGE/install.sh"
chmod 0755 "$STAGE/install.sh"
(cd "$STAGE" && find . -type f -printf '%P\n' | LC_ALL=C sort > "$STAGE_PARENT/files.txt")
mv "$STAGE_PARENT/files.txt" "$STAGE/installed_files.txt"

ARCHIVE="$OUT/$NAME.tar.gz"
[ ! -e "$ARCHIVE" ] || { echo "$ARCHIVE already exists" >&2; exit 1; }

# The time of the commit for every file, so that the same files always make the same archive.
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$(git -C "$HEX" log -1 --format=%ct)" -cf - -C "$STAGE_PARENT" "$NAME" | gzip -9n > "$ARCHIVE"

(cd "$OUT" && sha256sum "$NAME.tar.gz" > "$NAME.tar.gz.sha256")
size=$(stat -c %s "$ARCHIVE" 2>/dev/null || wc -c < "$ARCHIVE")
echo "$NAME.tar.gz  $size bytes  $(cut -d' ' -f1 "$ARCHIVE.sha256")"
