#!/bin/sh
# Собирает dist/CodeCatcher-mac.dmg: одна программа для процессоров Apple и Intel
set -eu
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=11.0
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  rustup target add "$target"
  cargo build --release --target "$target"
done
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
root=target/package
app="$root/Code Catcher.app"
rm -rf "$root"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$root/icon.iconset" dist
lipo -create -output "$app/Contents/MacOS/codecatcher" \
  target/aarch64-apple-darwin/release/codecatcher target/x86_64-apple-darwin/release/codecatcher
for size in 16 32 128 256; do
  sips -z $size $size assets/icon.png --out "$root/icon.iconset/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) assets/icon.png --out "$root/icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$root/icon.iconset" -o "$app/Contents/Resources/icon.icns"
rm -r "$root/icon.iconset"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>io.github.codecatcher</string>
<key>CFBundleName</key><string>Code Catcher</string>
<key>CFBundleExecutable</key><string>codecatcher</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleVersion</key><string>$version</string>
<key>LSMinimumSystemVersion</key><string>11.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
# подпись «без имени»: без неё процессоры Apple программу не запустят
codesign --force --deep --sign - "$app"
ln -s /Applications "$root/Applications"
hdiutil create -volname "Code Catcher" -srcfolder "$root" -ov -format UDZO dist/CodeCatcher-mac.dmg
