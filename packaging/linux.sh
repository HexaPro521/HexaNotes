#!/bin/bash
# Packages a Linux build into dist/release: a .deb and a .tar.gz.
# Usage: linux.sh [x64|x86|armv7]
set -euo pipefail
cd "$(dirname "$0")/.."
arch=${1:-x64}
case $arch in
  x64) debian=amd64 program=target/release/hexanotes ;;
  x86) debian=i386 program=target/i686-unknown-linux-gnu/release/hexanotes ;;
  armv7) debian=armhf program=target/armv7-unknown-linux-gnueabihf/release/hexanotes ;;
  *) echo "unknown architecture: $arch" >&2; exit 1 ;;
esac
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=dist/release
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

folder="$work/HexaNotes-$version"
mkdir "$folder"
install -m755 "$program" packaging/install.sh "$folder"
install -m644 packaging/hexanotes.desktop assets/fonts/Inter-LICENSE.txt "$folder"
install -m644 web/icon-512.png "$folder/hexanotes.png"
tar -czf "$out/HexaNotes-$version-linux-$arch.tar.gz" --owner=0 --group=0 -C "$work" "HexaNotes-$version"

deb="$work/deb"
install -Dm755 "$program" "$deb/usr/bin/hexanotes"
install -Dm644 packaging/hexanotes.desktop "$deb/usr/share/applications/hexanotes.desktop"
install -Dm644 "vendor/hexa-ui/mime/hexanotes.xml" "$deb/usr/share/mime/packages/hexanotes.xml"
install -Dm644 web/icon-512.png "$deb/usr/share/icons/hicolor/512x512/apps/hexanotes.png"
install -Dm644 assets/fonts/Inter-LICENSE.txt "$deb/usr/share/doc/hexanotes/Inter-LICENSE.txt"
mkdir "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<END
Package: hexanotes
Version: $version
Architecture: $debian
Maintainer: HexaPro521 <224296389+HexaPro521@users.noreply.github.com>
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libgl1, libegl1, libfontconfig1, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcursor1, libxi6
Recommends: xdg-desktop-portal, xdg-utils
Section: editors
Priority: optional
Description: Local-first Markdown note-taking app
 Notes stay on this computer. There is no account and no syncing.
END
dpkg-deb --build --root-owner-group "$deb" "$out/HexaNotes-$version-linux-$arch.deb"
