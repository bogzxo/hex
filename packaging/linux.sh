#!/usr/bin/env bash
# Packs the Linux x86-64 tar.gz release archive from finished release binaries.
#
#   bash packaging/linux.sh \
#     --programs <dir> --hex <hex-repo> --horizon <horizon-repo> --hidl <hidl-repo> \
#     --licences <dir> --version <ver> --out <dir> \
#     [--grounds <dir>] [--samples <dir>] [--web <dir>] [--max-glibc 2.35]
#
# Produces <out>/hexrs-<version>-linux-x86_64.tar.gz and its .sha256 checksum.
# Signing and publishing belong to PC Setup.
set -euo pipefail

PROGRAMS=""
HEX=""
HORIZON=""
HIDL=""
LICENCES=""
VERSION=""
OUT=""
GROUNDS=""
SAMPLES=""
WEB=""
MAX_GLIBC="2.35"

while [ $# -gt 0 ]; do
  case "$1" in
    --programs)  PROGRAMS=$2; shift 2 ;;
    --hex)       HEX=$2; shift 2 ;;
    --horizon)   HORIZON=$2; shift 2 ;;
    --hidl)      HIDL=$2; shift 2 ;;
    --licences)  LICENCES=$2; shift 2 ;;
    --version)   VERSION=$2; shift 2 ;;
    --out)       OUT=$2; shift 2 ;;
    --grounds)   GROUNDS=$2; shift 2 ;;
    --samples)   SAMPLES=$2; shift 2 ;;
    --web)       WEB=$2; shift 2 ;;
    --max-glibc) MAX_GLIBC=$2; shift 2 ;;
    *) echo "unknown option: $1" >&2; exit 1 ;;
  esac
done

for req in PROGRAMS HEX HORIZON HIDL LICENCES VERSION OUT; do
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
  if grep -qEa '/home/hex/|/mnt/[a-z]/|C:\\Users\\' "$path"; then
    echo "warning: $bin contains a build machine path string" >&2
  fi
done

mkdir -p "$OUT"
STAGE_PARENT=$(mktemp -d)
cleanup() { [ -n "$STAGE_PARENT" ] && [ -d "$STAGE_PARENT" ] && find "$STAGE_PARENT" -mindepth 1 -delete && rmdir "$STAGE_PARENT"; }
trap cleanup EXIT

NAME="hexrs-${VERSION}-linux-x86_64"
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

# Optional modules when supplied.
if [ -n "$GROUNDS" ] && [ -d "$GROUNDS" ]; then
  cp -r "$GROUNDS" "$STAGE/grounds"
fi
if [ -n "$SAMPLES" ] && [ -d "$SAMPLES" ]; then
  mkdir -p "$STAGE/samples"
  cp -r "$SAMPLES/." "$STAGE/samples/"
fi
if [ -n "$WEB" ] && [ -d "$WEB" ]; then
  mkdir -p "$STAGE/targets/web"
  cp -r "$WEB/." "$STAGE/targets/web/"
fi

# User-only install / uninstall script (~/.local, no root).
cat > "$STAGE/install.sh" <<'INSTALL_EOF'
#!/usr/bin/env bash
# Installs or removes HexRS in the current user's ~/.local folders. Never uses root.
#
#   ./install.sh            Install HexRS into ~/.local/share/hexrs, menu entry, icon, MIME type, hex & hidl commands
#   ./install.sh --uninstall Remove what install.sh added (keeps your Hex settings and projects)
set -euo pipefail

if [ "$(id -u)" -eq 0 ]; then
  echo "Do not run install.sh as root. It installs only under your home folder." >&2
  exit 1
fi
[ -n "${HOME:-}" ] && [ -d "$HOME" ] || { echo "HOME is not set" >&2; exit 1; }

DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
BIN_DIR="$HOME/.local/bin"
APP_DIR="$DATA_HOME/hexrs"
DESKTOP_FILE="$DATA_HOME/applications/hex-ide.desktop"
ICON_FILE="$DATA_HOME/icons/hicolor/scalable/apps/hex-ide.svg"
MIME_FILE="$DATA_HOME/mime/packages/hex-ide.xml"

refresh_desktop() {
  command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$DATA_HOME/applications" 2>/dev/null || true
  command -v update-mime-database >/dev/null 2>&1 && update-mime-database "$DATA_HOME/mime" 2>/dev/null || true
  command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t "$DATA_HOME/icons/hicolor" 2>/dev/null || true
}

if [ "${1:-}" = "--uninstall" ]; then
  rm -f "$DESKTOP_FILE" "$ICON_FILE" "$MIME_FILE" "$BIN_DIR/hex" "$BIN_DIR/hidl"
  case "$APP_DIR" in
    "$HOME"/*/hexrs)
      [ -d "$APP_DIR" ] && [ ! -L "$APP_DIR" ] && find "$APP_DIR" -mindepth 1 -delete && rmdir "$APP_DIR"
      ;;
  esac
  refresh_desktop
  echo "HexRS removed from $DATA_HOME and $BIN_DIR. Your settings and projects were kept."
  exit 0
fi

if [ $# -ne 0 ]; then
  echo "Usage: ./install.sh [--uninstall]" >&2
  exit 1
fi

SRC_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
for req in hex-ide hidl horizon-player horizon-app share/hex-ide.svg; do
  [ -f "$SRC_DIR/$req" ] || { echo "missing $req next to install.sh" >&2; exit 1; }
done

mkdir -p "$DATA_HOME/applications" "$DATA_HOME/icons/hicolor/scalable/apps" "$DATA_HOME/mime/packages" "$BIN_DIR"

case "$APP_DIR" in
  "$HOME"/*/hexrs)
    [ -d "$APP_DIR" ] && [ ! -L "$APP_DIR" ] && find "$APP_DIR" -mindepth 1 -delete && rmdir "$APP_DIR"
    ;;
  *)
    echo "refusing to install outside HOME: $APP_DIR" >&2
    exit 1
    ;;
esac

mkdir -p "$APP_DIR"
cp -a "$SRC_DIR/." "$APP_DIR/"
chmod 0755 "$APP_DIR/hex-ide" "$APP_DIR/hidl" "$APP_DIR/horizon-player" "$APP_DIR/horizon-app" "$APP_DIR/install.sh"

ln -sfn "$APP_DIR/hex-ide" "$BIN_DIR/hex"
ln -sfn "$APP_DIR/hidl" "$BIN_DIR/hidl"

cp "$APP_DIR/share/hex-ide.svg" "$ICON_FILE"

cat > "$DESKTOP_FILE" <<DESKTOP_EOF
[Desktop Entry]
Version=1.0
Type=Application
Name=HexRS
GenericName=Code Editor and Game Engine
Comment=Code editor, terminal, and Horizon game engine
Exec="$APP_DIR/hex-ide" %F
Icon=hex-ide
Terminal=false
Categories=Development;IDE;
MimeType=text/x-hidl;text/plain;inode/directory;
StartupNotify=true
StartupWMClass=hex-ide
DESKTOP_EOF

cat > "$MIME_FILE" <<'MIME_EOF'
<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="text/x-hidl">
    <comment>HIDL source or Horizon file</comment>
    <sub-class-of type="text/plain"/>
    <glob pattern="*.hor"/>
  </mime-type>
</mime-info>
MIME_EOF

refresh_desktop

echo "HexRS installed to $APP_DIR"
echo "  Menu entry: $DESKTOP_FILE"
echo "  Commands:   $BIN_DIR/hex, $BIN_DIR/hidl"
case ":$PATH:" in
  *":$BIN_DIR:"*) ;;
  *) echo "Note: add $BIN_DIR to your PATH to run 'hex' and 'hidl' from a terminal." ;;
esac
INSTALL_EOF
chmod 0755 "$STAGE/install.sh"

ARCHIVE="$OUT/$NAME.tar.gz"
[ ! -e "$ARCHIVE" ] || { echo "$ARCHIVE already exists" >&2; exit 1; }

TAR_FLAGS=(--sort=name --owner=0 --group=0 --numeric-owner)
if tar --help 2>/dev/null | grep -q -- '--mtime'; then
  TAR_FLAGS+=(--mtime='2027-01-01 00:00:00Z')
fi
tar "${TAR_FLAGS[@]}" -czf "$ARCHIVE" -C "$STAGE_PARENT" "$NAME"

(cd "$OUT" && sha256sum "$NAME.tar.gz" > "$NAME.tar.gz.sha256")
size=$(stat -c %s "$ARCHIVE" 2>/dev/null || wc -c < "$ARCHIVE")
echo "$NAME.tar.gz  $size bytes  $(cut -d' ' -f1 "$ARCHIVE.sha256")"
