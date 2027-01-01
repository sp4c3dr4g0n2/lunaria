#!/bin/sh
# Builds Velatura and installs it for this user only, without administrator rights. This kind of installation can update itself.
# Usage: scripts/install-user.sh            build and install
#        scripts/install-user.sh remove     remove the program, keeping your data
set -eu
cd "$(dirname "$0")/.."
data="${XDG_DATA_HOME:-$HOME/.local/share}"
root="$data/velatura-app"
entry="$data/applications/app.velatura.desktop"

if [ "${1:-}" = remove ]; then
  rm -rf "$root"
  rm -f "$HOME/.local/bin/velatura" "$entry" "$data/icons/hicolor/128x128/apps/velatura.png"
  echo "Removed. Your data stays in $data/app.velatura.desktop and in your workspace folder."
  exit 0
fi

[ -d node_modules ] || npm ci
npm run build
(cd src-tauri && cargo build --release --features tauri/custom-protocol)

new="$root/versions/$(date +%Y%m%d-%H%M%S)"
mkdir -p "$new" "$HOME/.local/bin" "$data/applications" "$data/icons/hicolor/128x128/apps"
install -m 755 src-tauri/target/release/velatura "$new/velatura"
[ ! -e "$root/current" ] || ln -sfn "$(readlink -f "$root/current")" "$root/previous"
ln -sfn "$new" "$root/current"
install -m 755 scripts/launcher.sh "$root/velatura"
ln -sfn "$root/velatura" "$HOME/.local/bin/velatura"
install -m 644 src-tauri/icons/128x128.png "$data/icons/hicolor/128x128/apps/velatura.png"
cat > "$entry" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Velatura
Comment=Autonomous AI executive assistant
Comment[it]=Assistente esecutivo autonomo con IA
Exec="$root/velatura"
Icon=velatura
Terminal=false
Categories=Office;
StartupWMClass=velatura
DESKTOP
command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" || true
echo "Installed. Open Velatura from the application menu or run: velatura"
