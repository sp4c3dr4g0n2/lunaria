#!/bin/sh
# Builds Lunaria and installs it for this user only, without administrator rights. This kind of installation can update itself.
# Usage: scripts/install-user.sh            build and install
#        scripts/install-user.sh remove     remove the program, keeping your data
set -eu
cd "$(dirname "$0")/.."
data="${XDG_DATA_HOME:-$HOME/.local/share}"
root="$data/lunaria-app"
entry="$data/applications/lunaria.desktop"

if [ "${1:-}" = remove ]; then
  rm -rf "$root"
  rm -f "$HOME/.local/bin/lunaria" "$entry" "$data/icons/hicolor/128x128/apps/lunaria.png"
  echo "Removed. Your data stays in $data/app.velatura.desktop and in your workspace folder."
  exit 0
fi

[ -d node_modules ] || npm ci
npm run build
(cd src-tauri && cargo build --release --features tauri/custom-protocol)

new="$root/versions/$(date +%Y%m%d-%H%M%S)"
mkdir -p "$new" "$HOME/.local/bin" "$data/applications" "$data/icons/hicolor/128x128/apps"
install -m 755 src-tauri/target/release/lunaria "$new/lunaria"
[ ! -e "$root/current" ] || ln -sfn "$(readlink -f "$root/current")" "$root/previous"
ln -sfn "$new" "$root/current"
install -m 755 scripts/launcher.sh "$root/lunaria"
ln -sfn "$root/lunaria" "$HOME/.local/bin/lunaria"
install -m 644 src-tauri/icons/128x128.png "$data/icons/hicolor/128x128/apps/lunaria.png"
cat > "$entry" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Lunaria
Comment=Autonomous AI executive assistant
Comment[it]=Assistente esecutivo autonomo con IA
Exec="$root/lunaria"
Icon=lunaria
Terminal=false
Categories=Office;
StartupWMClass=lunaria
DESKTOP
# The app was called Velatura before.
rm -f "$data/applications/app.velatura.desktop" "$HOME/.local/bin/velatura" "$data/icons/hicolor/128x128/apps/velatura.png"
command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" || true
echo "Installed. Open Lunaria from the application menu or run: lunaria"
