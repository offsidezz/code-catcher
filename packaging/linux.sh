#!/bin/sh
# Собирает dist/CodeCatcher-linux-amd64.deb и dist/CodeCatcher-linux-amd64.tar.gz
set -eu
cd "$(dirname "$0")/.."
cargo build --release
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
root=target/package
rm -rf "$root"
mkdir -p "$root/DEBIAN" "$root/usr/bin" "$root/usr/share/applications" "$root/usr/share/icons/hicolor/512x512/apps" dist
install -m 755 target/release/codecatcher "$root/usr/bin/codecatcher"
install -m 644 packaging/codecatcher.desktop "$root/usr/share/applications/"
install -m 644 assets/icon.png "$root/usr/share/icons/hicolor/512x512/apps/codecatcher.png"

tar -C "$root" -czf dist/CodeCatcher-linux-amd64.tar.gz usr

cat > "$root/DEBIAN/control" <<CONTROL
Package: codecatcher
Version: $version
Architecture: amd64
Maintainer: Code Catcher <noreply@github.com>
Section: mail
Priority: optional
Depends: libwebkit2gtk-4.1-0, libgtk-3-0 | libgtk-3-0t64, libayatana-appindicator3-1, libssl3 | libssl3t64, libxkbcommon0
Recommends: libcanberra-gtk3-module, zenity
Description: Catches confirmation codes from your mail
 Copies the code from a new letter and shows it in a small window.
CONTROL
dpkg-deb --root-owner-group --build "$root" dist/CodeCatcher-linux-amd64.deb
