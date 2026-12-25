#!/bin/sh
# Adds HexaNotes to the applications menu for the current user. No root needed.
set -e
cd "$(dirname "$0")"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm755 hexanotes "$HOME/.local/bin/hexanotes"
install -Dm644 hexanotes.png "$data/icons/hicolor/512x512/apps/hexanotes.png"
mkdir -p "$data/applications"
sed "s|^Exec=hexanotes|Exec=\"$HOME/.local/bin/hexanotes\"|" hexanotes.desktop > "$data/applications/hexanotes.desktop"
echo "Installed. Start HexaNotes from your applications menu."
