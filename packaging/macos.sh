#!/bin/bash
# Builds Corten.app for Intel and Apple silicon Macs, and dist/Corten-macOS.dmg to share.
# Run it on a Mac: ./packaging/macos.sh
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "$(uname)" != "Darwin" ]; then
  echo "This script only works on a Mac." >&2
  exit 1
fi
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
if ! command -v rustup >/dev/null; then
  echo "Install Rust first: https://rustup.rs" >&2
  exit 1
fi
if ! xcode-select -p >/dev/null 2>&1; then
  echo "Install Apple's command line tools first: xcode-select --install" >&2
  exit 1
fi

export MACOSX_DEPLOYMENT_TARGET=11.0
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app="dist/dmg/Corten.app"

echo "Building Corten $version. The first time takes several minutes."
rustup update stable
rustup target add --toolchain stable aarch64-apple-darwin x86_64-apple-darwin
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo +stable build --release --locked --target "$target"
done

rm -rf dist
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create -output "$app/Contents/MacOS/corten" \
  target/aarch64-apple-darwin/release/corten \
  target/x86_64-apple-darwin/release/corten
cp assets/icon.icns "$app/Contents/Resources/icon.icns"
sed "s/@VERSION@/$version/g" packaging/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

# A free local signature. Apple silicon Macs do not start apps without one.
codesign --force --sign - "$app"
codesign --verify --strict "$app"
"$app/Contents/MacOS/corten" --version

ln -s /Applications dist/dmg/Applications
hdiutil create -volname Corten -srcfolder dist/dmg -ov -format UDZO dist/Corten-macOS.dmg

echo
echo "Done: dist/Corten-macOS.dmg"
echo "Open it and drag Corten into Applications."
