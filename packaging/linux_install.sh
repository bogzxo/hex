#!/usr/bin/env bash
# Installs Hex for the current user, or removes it. Root isn't needed.
#
#   ./install.sh              the program, its menu entry, the file type .hor, and the commands hex and hidl
#   ./install.sh --uninstall  removes them again. Settings and projects stay
#
# The program lies in ~/.local/opt/hexrs. ~/.local/share/hexrs is where Hex keeps settings, keys and history, so nothing here ever goes there.
# Only what installed_files.txt names is deleted.
set -euo pipefail

fail() { echo "$1" >&2; exit 1; }
[ "$(id -u)" -ne 0 ] || fail "install.sh installs for one user and can't run as root."
[ -n "${HOME:-}" ] && [ -d "$HOME" ] || fail "HOME isn't set."
case "${1:-}" in "" | --uninstall) ;; *) fail "Usage: ./install.sh [--uninstall]" ;; esac
[ $# -le 1 ] || fail "Usage: ./install.sh [--uninstall]"

share="${XDG_DATA_HOME:-$HOME/.local/share}"
bin="$HOME/.local/bin"
program="$HOME/.local/opt/hexrs"
list=installed_files.txt
entry="$share/applications/hex-ide.desktop"
icon="$share/icons/hicolor/scalable/apps/hex-ide.svg"
type="$share/mime/packages/hex-ide.xml"

# Deletes what the list in this folder names, and the folders that are empty then. Anything else stays.
remove_program() {
  local folder=$1 name
  [ -d "$folder" ] || return 0
  [ ! -L "$folder" ] && [ -f "$folder/$list" ] || fail "$folder wasn't made by install.sh, so nothing in it was changed."
  while IFS= read -r name; do
    case "/$name/" in *"/../"* | "//"*) fail "$folder/$list names a file outside of the folder." ;; esac
    rm -f -- "$folder/$name"
  done < "$folder/$list"
  rm -f -- "$folder/$list"
  find "$folder" -depth -type d -empty -delete
  [ ! -d "$folder" ] || echo "$folder has other files in it and was kept."
}

refresh() {
  command -v update-desktop-database > /dev/null && update-desktop-database "$share/applications" 2> /dev/null || true
  command -v update-mime-database > /dev/null && update-mime-database "$share/mime" 2> /dev/null || true
  command -v gtk-update-icon-cache > /dev/null && gtk-update-icon-cache -q -f -t "$share/icons/hicolor" 2> /dev/null || true
}

# A command of the same name that belongs to something else isn't touched.
is_ours() { [ -L "$1" ] && [[ "$(readlink "$1")" == "$program/"* ]]; }

# An installation that was cut off between its two renames. The version from before comes back.
for left in "$program".old-*; do
  [ -f "$left/$list" ] || continue # only files of the person are left in it
  if [ -e "$program" ]; then remove_program "$left"; else mv -- "$left" "$program"; fi
done

if [ "${1:-}" = --uninstall ]; then
  remove_program "$program"
  for command in hex hidl; do ! is_ours "$bin/$command" || rm -f -- "$bin/$command"; done
  rm -f -- "$entry" "$icon" "$type"
  refresh
  echo "Hex was removed. Settings are still in $share/hexrs."
  exit 0
fi

from=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
[ "$from" != "$(cd "$program" 2> /dev/null && pwd -P)" ] || fail "This is the installed copy. Run install.sh from the folder of the downloaded archive."
[ -f "$from/$list" ] || fail "$list is missing. Extract the whole archive."
while IFS= read -r name; do [ -f "$from/$name" ] || fail "$name is missing. Extract the whole archive."; done < "$from/$list"
[ ! -e "$program" ] || { [ ! -L "$program" ] && [ -f "$program/$list" ]; } || fail "$program wasn't made by install.sh, or has your own files in it. Move it somewhere else first."

# The new version is complete before the installed one is moved, which goes on running if it is open.
mkdir -p "$(dirname "$program")" "$bin" "$(dirname "$entry")" "$(dirname "$icon")" "$(dirname "$type")"
new=$(mktemp -d "$program.new-XXXXXX")
trap '[ ! -d "$new" ] || rm -rf -- "$new"' EXIT
while IFS= read -r name; do mkdir -p "$new/$(dirname "$name")"; cp -- "$from/$name" "$new/$name"; done < "$from/$list"
cp -- "$from/$list" "$new/$list"
chmod 0755 "$new"
if [ -d "$program" ]; then
  old="$program.old-$$"
  mv -- "$program" "$old"
  mv -- "$new" "$program" || { mv -- "$old" "$program"; fail "The new version couldn't be put in place. The installed one wasn't changed."; }
  remove_program "$old"
else
  mv -- "$new" "$program"
fi

for pair in hex=hex-ide hidl=hidl; do
  command=${pair%=*}
  if [ -e "$bin/$command" ] || [ -L "$bin/$command" ]; then
    is_ours "$bin/$command" || { echo "$bin/$command belongs to something else and was kept."; continue; }
  fi
  ln -sfn "$program/${pair#*=}" "$bin/$command"
done

cp -- "$program/share/hex-ide.svg" "$icon"
cat > "$entry" <<ENTRY
[Desktop Entry]
Version=1.0
Type=Application
Name=HexRS
GenericName=Code Editor
Comment=Editor, terminal, debugger and the Horizon engine
Exec="$program/hex-ide" %F
Icon=hex-ide
Terminal=false
Categories=Development;IDE;
MimeType=text/x-hidl;text/plain;
StartupNotify=true
StartupWMClass=hex-ide
ENTRY
cat > "$type" <<'TYPE'
<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="text/x-hidl">
    <comment>HIDL file</comment>
    <sub-class-of type="text/plain"/>
    <glob pattern="*.hor"/>
  </mime-type>
</mime-info>
TYPE
refresh

echo "Hex was installed in $program."
case ":$PATH:" in *":$bin:"*) ;; *) echo "The commands hex and hidl are in $bin, which isn't in PATH." ;; esac
