#!/bin/bash
# Updates Corten on this Mac only: builds it quickly and puts it in Applications.
# To make the file that other people download, use ./packaging/macos.sh instead.
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "$(uname)" != "Darwin" ]; then
  echo "This script only works on a Mac." >&2
  exit 1
fi
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

echo "Building. The first time takes several minutes, later updates are much faster."
export MACOSX_DEPLOYMENT_TARGET=11.0
cargo build --locked --profile quick \
  --config 'profile.quick.inherits="release"' \
  --config 'profile.quick.lto=false' \
  --config 'profile.quick.incremental=true' \
  --config 'profile.quick.codegen-units=256'

# Replacing a running app could break it, and it may hold unsaved work.
app="/Applications/Corten.app"
while pgrep -f "$app/Contents/MacOS/corten" >/dev/null; do
  read -r -p "Quit Corten (Cmd+Q), then press Enter here. "
done

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
new="target/quick/Corten.app"
rm -rf "$new"
mkdir -p "$new/Contents/MacOS" "$new/Contents/Resources"
cp target/quick/corten "$new/Contents/MacOS/corten"
cp assets/icon.icns "$new/Contents/Resources/icon.icns"
sed "s/@VERSION@/$version/g" packaging/Info.plist > "$new/Contents/Info.plist"
codesign --force --sign - "$new"

rm -rf "$app"
cp -R "$new" "$app"
echo "Corten $version is in Applications."
open "$app"
