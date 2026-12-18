#!/bin/bash
set -euo pipefail
arch="${1:-$(uname -m)}"
app="src-tauri/target/release/bundle/macos/Atlas.app"
bin=$(plutil -extract CFBundleExecutable raw "$app/Contents/Info.plist")
lipo -verify_arch "$arch" "$app/Contents/MacOS/$bin"
codesign --force --deep --sign - "$app"
codesign --verify --deep --strict "$app"
# Verify the packaged app can keep both UI event loops alive on the runner.
if [[ "${GITHUB_ACTIONS:-}" == true ]]; then
  "$app/Contents/MacOS/$bin" &
  host=$!
  trap 'kill "$host" 2>/dev/null || true' EXIT
  sleep 8
  kill -0 "$host"
  ps -axo ppid=,command= | awk -v pid="$host" '$1==pid && /--atlas-map/ {found=1} END {exit !found}'
  kill "$host"
  wait "$host" || true
  trap - EXIT
fi
stage=$(mktemp -d)
ditto "$app" "$stage/Atlas.app"
ln -s /Applications "$stage/Applications"
image="Atlas-macOS-$arch.dmg"
hdiutil create -volname Atlas -srcfolder "$stage" -format UDZO -ov "$image"
hdiutil verify "$image"
shasum -a 256 "$image" > "$image.sha256"
