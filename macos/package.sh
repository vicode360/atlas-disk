#!/bin/bash
set -euo pipefail
arch="${1:-$(uname -m)}"
app="src-tauri/target/release/bundle/macos/Atlas.app"
bin=$(plutil -extract CFBundleExecutable raw "$app/Contents/Info.plist")
lipo -verify_arch "$arch" "$app/Contents/MacOS/$bin"
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"
stage=$(mktemp -d)
ditto "$app" "$stage/Atlas.app"
ln -s /Applications "$stage/Applications"
image="Atlas-macOS-$arch.dmg"
hdiutil create -volname Atlas -srcfolder "$stage" -format UDZO -ov "$image"
hdiutil verify "$image"
shasum -a 256 "$image" > "$image.sha256"
